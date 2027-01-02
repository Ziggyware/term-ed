//! Round 39 packet P3: live-input adapters for UE-536..UE-540
//! (counterfactual test selection, dependency migration verification,
//! provider failover audit, build warning feed audit, settings
//! legacy-key feed), UE-531 (MCP capability drift quarantine),
//! UE-603 (stall-clock integrity) and UE-604 (context-pack staleness
//! invalidation on edit).
//!
//! These panels fed their engines `&[]` (UE-536 fed one synthetic
//! working-tree row with every count zero). They now compute from
//! real state, gathered once per panel open:
//!
//! - the git working tree (status, `git diff HEAD`, manifests at
//!   HEAD vs on disk) and a bounded lexical scan of workspace Rust
//!   sources (test discovery, dependency call sites) — labeled
//!   lexical wherever it bounds a verdict, never a type checker;
//! - configured providers, the agent trace (permission waits,
//!   progress gaps, model routing, errors), roster nodes, open
//!   buffers with document revisions, and AI policy settings
//!   (budgets, stall threshold, contract deadline);
//! - the real settings files in `LiveInputs::settings_files`,
//!   diffed key-by-key against the serialized `Preferences::default`
//!   shape plus the loader's known renames/removals;
//! - the discovered MCP hub inventory and the sealed schema
//!   baseline (`mcp-schema-baseline.txt`, read via `ai_live_mcp`);
//! - persisted stores under `<workspace>/.termed/`: the existing
//!   `orchestration-warnings.jsonl` + `orchestration-warning-budget.json`
//!   ratchet, `orchestration-provider-outcomes.jsonl`,
//!   `context-claims.jsonl` / `context-packs.jsonl`, and new custody
//!   ledgers this packet introduces (below).
//!
//! Honesty rules (round-37/38 pattern): absent stores are honest
//! empty states naming the path and what populates it; malformed
//! lines are counted; unknown quantities (suite wall-time before a
//! timed run, a baseline approver the baseline file does not record,
//! task-output age) are named unknown and surface as engine
//! violations instead of being invented. Opening a panel never
//! manufactures consent, approval, or a baseline: snapshots recorded
//! here are deduped observations, and only a ledger record written
//! by whoever obtained Michael's approval counts as approval.
//!
//! New ledgers (JSONL, append-only, deduped by content hash where a
//! panel is the writer):
//! - `custody-test-selections.jsonl` — recorded selections
//!   ({change, changed_symbols, selected_tests, covered_symbols,
//!   predicted_failure_tests, unselected_risky_tests, flaky_tests,
//!   budget_tests, full_suite_tests, selected_seconds,
//!   full_suite_seconds, hash, ts}); panel opens append the live
//!   working-tree selection they computed.
//! - `custody-dependency-migrations.jsonl` — planned migrations
//!   ({dependency, from_version, to_version, breaking_changes,
//!   call_sites_total/updated/verified, unverified_usages,
//!   rollback_pin, tests_passed, tests_total}); read here, written
//!   by whoever plans a migration via `record_dependency_migration`.
//! - `custody-provider-failovers.jsonl` — per-request failover
//!   chains ({request, configured_providers, attempted_providers,
//!   failed_providers, failure_causes, succeeded_provider,
//!   cost_cents, budget_cents, latency_ms, latency_budget_ms});
//!   written by the router via `record_provider_failover`.
//! - `custody-warning-feeds.jsonl` — warning-feed snapshots
//!   ({hash, ts, warnings: ["file|message", …]}); the previous
//!   snapshot is the known set the next open diffs against.
//! - `custody-capability-snapshots.jsonl` — latest advertised tool
//!   inventory per server ({hash, ts, servers: [{server, tools:
//!   ["name|authority|schema_hash", …]}]}); an observation, never
//!   an approval. Approvals live in
//!   `custody-capability-approvals.jsonl` ({server, approved_by,
//!   ts}), read here and never written by a panel open.
//! - `custody-stall-clock.jsonl` — recorded stall-clock audits
//!   ({agent, heartbeat_resets_stall,
//!   tool_only_stream_counts_progress, cold_start_false_stall,
//!   stall_threshold_ms, task_deadline_ms, paused_for_approval_ms,
//!   approval_pause_excluded}); written via `record_stall_clock`.
//! - `custody-context-staleness.jsonl` — guard audits ({hash, ts,
//!   pack, stale_claims, claims}); panel opens append deduped.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::agent_trace::TraceEventKind;
use super::ai_custody::{
    CapabilitySnapshot, DependencyMigration, LegacySetting, ProviderFailover, TestSelection,
    WarningFeed, capability_drift_lines, dependency_migration_verification_lines, legacy_key_lines,
    provider_failover_lines, test_selection_lines, warning_feed_lines,
};
use super::ai_governance::parse_build_warnings;
use super::ai_live_harness as harness;
use super::ai_live_mcp::{self, BaselineState};
use super::ai_live_orchestration::LiveInputs;
use super::ai_sentinel::{
    ContextStaleness, StallClock, context_staleness_lines, stall_clock_lines,
};
use super::mcp_hub::Hub;
use super::research::{Authority, classify_tool_authority};
use super::scm;

// ---------- persisted stores (.termed/) ----------

pub fn test_selections_path(root: &Path) -> PathBuf {
    harness::store_path(root, "custody-test-selections.jsonl")
}
pub fn dependency_migrations_path(root: &Path) -> PathBuf {
    harness::store_path(root, "custody-dependency-migrations.jsonl")
}
pub fn provider_failovers_path(root: &Path) -> PathBuf {
    harness::store_path(root, "custody-provider-failovers.jsonl")
}
pub fn warning_feeds_path(root: &Path) -> PathBuf {
    harness::store_path(root, "custody-warning-feeds.jsonl")
}
pub fn capability_snapshots_path(root: &Path) -> PathBuf {
    harness::store_path(root, "custody-capability-snapshots.jsonl")
}
pub fn capability_approvals_path(root: &Path) -> PathBuf {
    harness::store_path(root, "custody-capability-approvals.jsonl")
}
pub fn stall_clock_path(root: &Path) -> PathBuf {
    harness::store_path(root, "custody-stall-clock.jsonl")
}
pub fn context_staleness_path(root: &Path) -> PathBuf {
    harness::store_path(root, "custody-context-staleness.jsonl")
}

/// Freshness bound for a build-warning feed, minutes. Panel policy,
/// named in the panel so it is never mistaken for a measurement.
pub const WARNING_FEED_FRESHNESS_MINUTES: u64 = 120;
/// Bounds for the lexical source scan: enough for this workspace,
/// capped so a panel open never walks an unbounded tree.
pub const MAX_SCAN_FILES: usize = 1_200;
pub const MAX_SCAN_FILE_BYTES: u64 = 512 * 1024;

// ---------- small pure helpers ----------

fn s(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}
fn u(row: &Value, key: &str) -> u64 {
    row.get(key).and_then(Value::as_u64).unwrap_or(0)
}
fn b(row: &Value, key: &str) -> bool {
    row.get(key).and_then(Value::as_bool).unwrap_or(false)
}
fn str_list(row: &Value, key: &str) -> Vec<String> {
    row.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn ledger_note(path: &Path, read: &harness::JsonlRead, populates: &str) -> String {
    if !read.present {
        format!(
            "ledger {} absent — {populates}; nothing invented in its place",
            path.display()
        )
    } else if read.malformed > 0 {
        format!(
            "ledger {}: {} record(s), {} malformed line(s) counted, file left untouched",
            path.display(),
            read.values.len(),
            read.malformed
        )
    } else {
        format!("ledger {}: {} record(s)", path.display(), read.values.len())
    }
}

/// Append `record` unless the ledger's last row carries the same
/// `hash`. Returns a note line describing what happened.
fn append_deduped(path: &Path, record: &Value, what: &str) -> String {
    let read = harness::read_jsonl(path);
    if let Some(last) = read.values.last() {
        if !s(record, "hash").is_empty() && s(last, "hash") == s(record, "hash") {
            return format!(
                "{what}: unchanged since last snapshot ({} row(s) in {})",
                read.values.len(),
                path.display()
            );
        }
    }
    match harness::append_jsonl(path, record) {
        Ok(()) => format!("{what}: snapshot recorded in {}", path.display()),
        Err(e) => format!("{what}: could not record snapshot: {e}"),
    }
}

fn git_out(root: &Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn head_rev(root: &Path) -> String {
    git_out(root, &["rev-parse", "--short", "HEAD"])
        .unwrap_or_else(|| "unknown (no git HEAD)".into())
}

/// Changed paths from the real git working tree; Err names why not.
fn changed_files(inputs: &LiveInputs) -> Result<Vec<String>, String> {
    scm::status(&inputs.root).map(|status| {
        status
            .entries
            .iter()
            .map(|entry| entry.path.clone())
            .collect()
    })
}

/// Content revision of a workspace file, same formula as
/// `ai_live_r37_context::file_rev` so pinned claim revisions compare
/// equal across panels: FNV of up to 512 KiB plus length.
fn file_rev(root: &Path, rel: &str) -> String {
    match std::fs::read(root.join(rel)) {
        Ok(bytes) => {
            let cap = bytes.len().min(512 * 1024);
            let text = String::from_utf8_lossy(&bytes[..cap]);
            format!("{}:{}", harness::fnv1a_hex(&text), bytes.len())
        }
        Err(_) => "missing".into(),
    }
}

fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Does `text` mention `symbol` as a whole identifier? Lexical.
pub fn mentions_symbol(text: &str, symbol: &str) -> bool {
    if symbol.is_empty() {
        return false;
    }
    let bytes = text.as_bytes();
    let needle = symbol.as_bytes();
    if needle.len() > bytes.len() {
        return false;
    }
    (0..=bytes.len() - needle.len()).any(|i| {
        &bytes[i..i + needle.len()] == needle
            && (i == 0 || !is_ident(bytes[i - 1]))
            && (i + needle.len() == bytes.len() || !is_ident(bytes[i + needle.len()]))
    })
}

/// `fn name` definitions on one source line, if any.
fn fn_name_on_line(line: &str) -> Option<String> {
    let idx = line.find("fn ")?;
    if idx > 0 && is_ident(line.as_bytes()[idx - 1]) {
        return None;
    }
    let rest = &line[idx + 3..];
    let name: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    (!name.is_empty()).then_some(name)
}

/// Bounded recursive scan of workspace Rust sources: root-relative
/// path -> text. Skips VCS/build/store directories; caps are named
/// in panels via the returned truncation flag.
fn scan_rust_sources(root: &Path) -> (BTreeMap<String, String>, bool) {
    fn walk(
        root: &Path,
        dir: &Path,
        depth: usize,
        out: &mut BTreeMap<String, String>,
        truncated: &mut bool,
    ) {
        if depth > 8 || out.len() >= MAX_SCAN_FILES {
            if out.len() >= MAX_SCAN_FILES {
                *truncated = true;
            }
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        for path in paths {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if path.is_dir() {
                if matches!(
                    name.as_str(),
                    ".git" | "target" | ".termed" | "node_modules" | ".hg" | ".svn"
                ) {
                    continue;
                }
                walk(root, &path, depth + 1, out, truncated);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                if out.len() >= MAX_SCAN_FILES {
                    *truncated = true;
                    return;
                }
                let Ok(meta) = std::fs::metadata(&path) else {
                    continue;
                };
                if meta.len() > MAX_SCAN_FILE_BYTES {
                    *truncated = true;
                    continue;
                }
                if let Ok(text) = std::fs::read_to_string(&path) {
                    let rel = path
                        .strip_prefix(root)
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|_| path.display().to_string());
                    out.insert(rel, text);
                }
            }
        }
    }
    let mut out = BTreeMap::new();
    let mut truncated = false;
    walk(root, root, 0, &mut out, &mut truncated);
    (out, truncated)
}

/// One discovered `#[test]` function (lexical).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredTest {
    pub name: String,
    pub file: String,
}

/// Discover tests in scanned sources: a `#[test]` attribute followed
/// within a few lines by a `fn` definition. Pure over the scan map.
pub fn discover_tests(sources: &BTreeMap<String, String>) -> Vec<DiscoveredTest> {
    let mut tests = Vec::new();
    for (file, text) in sources {
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            if !line.contains("#[test]") {
                continue;
            }
            for next in lines.iter().skip(i + 1).take(4) {
                if let Some(name) = fn_name_on_line(next) {
                    tests.push(DiscoveredTest {
                        name,
                        file: file.clone(),
                    });
                    break;
                }
            }
        }
    }
    tests.sort_by(|a, b| (&a.file, &a.name).cmp(&(&b.file, &b.name)));
    tests.dedup();
    tests
}

/// Changed/removed `fn` symbols from a unified diff: (symbols whose
/// definition line was added or removed, symbols only removed).
/// Pure; lexical.
pub fn diff_symbols(diff: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut added = BTreeSet::new();
    let mut removed = BTreeSet::new();
    for line in diff.lines() {
        if line.starts_with("+++") || line.starts_with("---") {
            continue;
        }
        if let Some(rest) = line.strip_prefix('+') {
            if let Some(name) = fn_name_on_line(rest) {
                added.insert(name);
            }
        } else if let Some(rest) = line.strip_prefix('-') {
            if let Some(name) = fn_name_on_line(rest) {
                removed.insert(name);
            }
        }
    }
    let only_removed: BTreeSet<String> = removed.difference(&added).cloned().collect();
    let changed: BTreeSet<String> = added.union(&removed).cloned().collect();
    (changed, only_removed)
}

// ---------- UE-536 counterfactual test selection ----------

fn selection_from_row(row: &Value) -> TestSelection {
    TestSelection {
        change: s(row, "change"),
        changed_symbols: str_list(row, "changed_symbols"),
        selected_tests: str_list(row, "selected_tests"),
        covered_symbols: str_list(row, "covered_symbols"),
        predicted_failure_tests: str_list(row, "predicted_failure_tests"),
        unselected_risky_tests: str_list(row, "unselected_risky_tests"),
        flaky_tests: str_list(row, "flaky_tests"),
        budget_tests: u(row, "budget_tests"),
        full_suite_tests: u(row, "full_suite_tests"),
        selected_seconds: u(row, "selected_seconds"),
        full_suite_seconds: u(row, "full_suite_seconds"),
    }
}

/// Writer for execution paths that record a selection (with its
/// budget and measured timings) for this audit.
pub fn record_test_selection(root: &Path, selection: &TestSelection) -> Result<(), String> {
    harness::append_jsonl(
        &test_selections_path(root),
        &json!({
            "change": selection.change,
            "changed_symbols": selection.changed_symbols,
            "selected_tests": selection.selected_tests,
            "covered_symbols": selection.covered_symbols,
            "predicted_failure_tests": selection.predicted_failure_tests,
            "unselected_risky_tests": selection.unselected_risky_tests,
            "flaky_tests": selection.flaky_tests,
            "budget_tests": selection.budget_tests,
            "full_suite_tests": selection.full_suite_tests,
            "selected_seconds": selection.selected_seconds,
            "full_suite_seconds": selection.full_suite_seconds,
            "ts": harness::now_unix(),
        }),
    )
}

/// UE-536: counterfactual test selection for the live working tree
/// plus any recorded selections. Changed symbols come from the real
/// `git diff HEAD`; tests are discovered lexically in workspace
/// sources; a test is selected when it lives in a changed file or
/// mentions a changed symbol; predicted failures are tests that
/// mention a symbol whose definition the diff removed, ranked by
/// how many removed symbols they mention. Suite wall-time and the
/// selection budget are unknown until a timed run / recorded
/// selection supplies them — the engine blocks on that honestly
/// instead of the panel inventing savings.
pub fn test_selection_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let ledger_path = test_selections_path(&inputs.root);
    let ledger = harness::read_jsonl(&ledger_path);
    let mut selections: Vec<TestSelection> = ledger.values.iter().map(selection_from_row).collect();
    let recorded = selections.len();

    let changed = changed_files(inputs);
    let (sources, truncated) = scan_rust_sources(&inputs.root);
    let tests = discover_tests(&sources);
    let mut notes: Vec<String> = Vec::new();
    match &changed {
        Ok(files) if !files.is_empty() => {
            let diff = scm::diff_text(&inputs.root).unwrap_or_default();
            let (mut symbols, removed_only) = diff_symbols(&diff);
            if symbols.is_empty() {
                // No definition lines moved: ground the selection in
                // the definitions the changed files actually carry.
                for file in files {
                    if let Some(text) = sources.get(file) {
                        for line in text.lines() {
                            if let Some(name) = fn_name_on_line(line) {
                                symbols.insert(name);
                            }
                        }
                    }
                }
                if !symbols.is_empty() {
                    notes.push(
                        "diff moved no fn definition lines; changed symbols are the definitions in the changed files (lexical)"
                            .into(),
                    );
                }
            }
            let changed_set: BTreeSet<&str> = files.iter().map(String::as_str).collect();
            // Per-file symbol mentions, computed once per file.
            let mut file_mentions: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
            for (file, text) in &sources {
                let mentioned: BTreeSet<&str> = symbols
                    .iter()
                    .map(String::as_str)
                    .filter(|symbol| mentions_symbol(text, symbol))
                    .collect();
                if !mentioned.is_empty() {
                    file_mentions.insert(file.as_str(), mentioned);
                }
            }
            let mut selected: Vec<String> = Vec::new();
            let mut covered: BTreeSet<String> = BTreeSet::new();
            let mut predicted: Vec<(usize, String)> = Vec::new();
            for test in &tests {
                let mentions = file_mentions.get(test.file.as_str());
                let in_changed = changed_set.contains(test.file.as_str());
                if in_changed || mentions.is_some() {
                    selected.push(test.name.clone());
                    if let Some(mentions) = mentions {
                        covered.extend(mentions.iter().map(|m| m.to_string()));
                    }
                }
                if !removed_only.is_empty() {
                    if let Some(text) = sources.get(&test.file) {
                        let hits = removed_only
                            .iter()
                            .filter(|symbol| mentions_symbol(text, symbol))
                            .count();
                        if hits > 0 {
                            predicted.push((hits, test.name.clone()));
                        }
                    }
                }
            }
            selected.sort();
            selected.dedup();
            predicted.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            let predicted_names: Vec<String> =
                predicted.into_iter().map(|(_, name)| name).collect();
            let flaky: Vec<String> = selections
                .iter()
                .flat_map(|sel| sel.flaky_tests.iter().cloned())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let live = TestSelection {
                change: format!(
                    "working tree @ {} ({} changed file(s))",
                    head_rev(&inputs.root),
                    files.len()
                ),
                changed_symbols: symbols.iter().cloned().collect(),
                selected_tests: selected,
                covered_symbols: covered.into_iter().collect(),
                predicted_failure_tests: predicted_names,
                unselected_risky_tests: Vec::new(),
                flaky_tests: flaky,
                // No budget or timed suite run is recorded for the
                // live tree; zero is the engine's unknown, named in
                // the notes below — never dressed up as savings.
                budget_tests: 0,
                full_suite_tests: tests.len() as u64,
                selected_seconds: 0,
                full_suite_seconds: 0,
            };
            let hash = harness::fnv1a_hex(&format!(
                "{}|{}|{}",
                live.change,
                live.changed_symbols.join(","),
                live.selected_tests.join(",")
            ));
            notes.push(append_deduped(
                &ledger_path,
                &json!({
                    "change": live.change,
                    "changed_symbols": live.changed_symbols,
                    "selected_tests": live.selected_tests,
                    "covered_symbols": live.covered_symbols,
                    "predicted_failure_tests": live.predicted_failure_tests,
                    "unselected_risky_tests": live.unselected_risky_tests,
                    "flaky_tests": live.flaky_tests,
                    "budget_tests": live.budget_tests,
                    "full_suite_tests": live.full_suite_tests,
                    "selected_seconds": live.selected_seconds,
                    "full_suite_seconds": live.full_suite_seconds,
                    "hash": hash,
                    "ts": harness::now_unix(),
                }),
                "live test selection",
            ));
            selections.retain(|sel| sel.change != live.change);
            selections.push(live);
        }
        Ok(_) => notes.push(
            "working tree is clean — no live selection to compute; recorded selections only".into(),
        ),
        Err(e) => notes.push(format!(
            "git status unavailable ({e}) — recorded selections only"
        )),
    }

    let mut lines = vec![harness::panel_header(
        "counterfactual test selection (UE-536)",
        &[
            ("recorded", recorded),
            ("discovered tests", tests.len()),
            ("scanned files", sources.len()),
        ],
    )];
    if truncated {
        lines.push(format!(
            "source scan truncated at {MAX_SCAN_FILES} files / {MAX_SCAN_FILE_BYTES} bytes per file — discovery is a lower bound"
        ));
    }
    if selections.is_empty() {
        lines.extend(harness::empty_state(
            "test selections",
            &ledger_path,
            "a dirty working tree (live selection computed on open) or record_test_selection from a test run",
        ));
    } else {
        lines.extend(test_selection_lines(&selections));
        lines.push(
            "live selection: budget and suite wall-time unknown until a timed run records them (record_test_selection) — savings are not claimed before then"
                .into(),
        );
    }
    if inputs.tests_failed > 0 {
        lines.push(format!(
            "last test run: {} passed, {} failed (names not carried in live inputs — failures are not attributed to selected tests here)",
            inputs.tests_passed, inputs.tests_failed
        ));
    }
    lines.extend(notes);
    lines.push(ledger_note(
        &ledger_path,
        &ledger,
        "panel opens append the live selection; test runs record budget/timings via record_test_selection",
    ));
    lines
}

// ---------- UE-537 dependency migration verification ----------

/// Dependency name -> declared version from a Cargo.toml text:
/// `[dependencies]` / `[dev-dependencies]` / `[build-dependencies]`
/// entries, string or inline-table form. Pure; lexical (no TOML
/// parser dependency), section-scoped so `[package] version` and
/// profile keys never leak in.
pub fn cargo_dependencies(text: &str) -> BTreeMap<String, String> {
    let mut deps = BTreeMap::new();
    let mut in_deps = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_deps = matches!(
                line,
                "[dependencies]" | "[dev-dependencies]" | "[build-dependencies]"
            ) || line.ends_with(".dependencies]")
                || line.ends_with(".dev-dependencies]")
                || line.ends_with(".build-dependencies]");
            continue;
        }
        if !in_deps || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((name, rest)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim().trim_matches('"').to_string();
        let rest = rest.trim();
        let version = if let Some(stripped) = rest.strip_prefix('"') {
            stripped.split('"').next().unwrap_or_default().to_string()
        } else if rest.starts_with('{') {
            // Inline table: find version = "..." inside it.
            rest.split("version")
                .nth(1)
                .and_then(|tail| tail.split('"').nth(1))
                .unwrap_or_default()
                .to_string()
        } else {
            String::new()
        };
        if !name.is_empty() {
            deps.insert(name, version);
        }
    }
    deps
}

/// Dependency name -> declared version from a package.json text
/// (`dependencies` + `devDependencies`). Pure.
pub fn package_dependencies(text: &str) -> BTreeMap<String, String> {
    let mut deps = BTreeMap::new();
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return deps;
    };
    for section in ["dependencies", "devDependencies"] {
        if let Some(map) = value.get(section).and_then(Value::as_object) {
            for (name, version) in map {
                deps.insert(
                    name.clone(),
                    version.as_str().unwrap_or_default().to_string(),
                );
            }
        }
    }
    deps
}

/// Leading numeric major of a version requirement (`^1.2`, `=2`,
/// `>=3.0`); None when unparseable. Pure.
pub fn version_major(version: &str) -> Option<u64> {
    let digits: String = version
        .trim()
        .trim_start_matches(['^', '~', '=', '>', '<', ' '])
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

fn migration_from_row(row: &Value) -> DependencyMigration {
    DependencyMigration {
        dependency: s(row, "dependency"),
        from_version: s(row, "from_version"),
        to_version: s(row, "to_version"),
        breaking_changes: str_list(row, "breaking_changes"),
        call_sites_total: u(row, "call_sites_total"),
        call_sites_updated: u(row, "call_sites_updated"),
        call_sites_verified: u(row, "call_sites_verified"),
        unverified_usages: str_list(row, "unverified_usages"),
        rollback_pin: s(row, "rollback_pin"),
        tests_passed: u(row, "tests_passed"),
        tests_total: u(row, "tests_total"),
    }
}

/// Writer for whoever plans a migration: breaking changes, call-site
/// accounting and the rollback pin land here before the upgrade.
pub fn record_dependency_migration(
    root: &Path,
    migration: &DependencyMigration,
) -> Result<(), String> {
    harness::append_jsonl(
        &dependency_migrations_path(root),
        &json!({
            "dependency": migration.dependency,
            "from_version": migration.from_version,
            "to_version": migration.to_version,
            "breaking_changes": migration.breaking_changes,
            "call_sites_total": migration.call_sites_total,
            "call_sites_updated": migration.call_sites_updated,
            "call_sites_verified": migration.call_sites_verified,
            "unverified_usages": migration.unverified_usages,
            "rollback_pin": migration.rollback_pin,
            "tests_passed": migration.tests_passed,
            "tests_total": migration.tests_total,
            "ts": harness::now_unix(),
        }),
    )
}

/// UE-537: dependency migrations in flight — declared versions in
/// the on-disk manifests (Cargo.toml, package.json) diffed against
/// the same manifests at HEAD, plus planned migrations from the
/// ledger (which win per dependency, carrying the breaking-change
/// and verification accounting a manifest diff cannot know).
/// Call sites are lexical file mentions of the crate/package name;
/// usages outside the changed files are unverified and block.
pub fn dependency_migration_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let ledger_path = dependency_migrations_path(&inputs.root);
    let ledger = harness::read_jsonl(&ledger_path);
    let mut migrations: Vec<DependencyMigration> =
        ledger.values.iter().map(migration_from_row).collect();
    let recorded = migrations.len();
    let planned: BTreeSet<String> = migrations.iter().map(|m| m.dependency.clone()).collect();

    let changed: BTreeSet<String> = changed_files(inputs)
        .map(|files| files.into_iter().collect())
        .unwrap_or_default();
    let (sources, truncated) = scan_rust_sources(&inputs.root);
    let mut manifests_found: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for (file, parse) in [
        (
            "Cargo.toml",
            cargo_dependencies as fn(&str) -> BTreeMap<String, String>,
        ),
        ("package.json", package_dependencies),
    ] {
        let Ok(current_text) = std::fs::read_to_string(inputs.root.join(file)) else {
            continue;
        };
        manifests_found.push(file.to_string());
        let current = parse(&current_text);
        let head_text = git_out(&inputs.root, &["show", &format!("HEAD:{file}")]);
        let Some(head_text) = head_text else {
            notes.push(format!(
                "{file} has no HEAD version to diff against (new or uncommitted manifest) — {} declared dependenc(ies) not audited as migrations",
                current.len()
            ));
            continue;
        };
        let head = parse(&head_text);
        for (name, to_version) in &current {
            let Some(from_version) = head.get(name) else {
                continue; // newly added dependency, not a migration
            };
            if from_version == to_version || planned.contains(name) {
                continue;
            }
            // Lexical call sites: files mentioning the crate name
            // (dashes become underscores in Rust paths).
            let ident = name.replace('-', "_");
            let mut sites: Vec<String> = sources
                .iter()
                .filter(|(_, text)| mentions_symbol(text, &ident))
                .map(|(path, _)| path.clone())
                .collect();
            sites.sort();
            let updated = sites.iter().filter(|path| changed.contains(*path)).count() as u64;
            let unverified: Vec<String> = sites
                .iter()
                .filter(|path| !changed.contains(*path))
                .cloned()
                .collect();
            let breaking = match (version_major(from_version), version_major(to_version)) {
                (Some(from), Some(to)) if from != to => vec![format!(
                    "major version bump {from_version} -> {to_version} (breaking changes unrecorded — plan the migration in the ledger)"
                )],
                _ => Vec::new(),
            };
            migrations.push(DependencyMigration {
                dependency: name.clone(),
                from_version: from_version.clone(),
                to_version: to_version.clone(),
                breaking_changes: breaking,
                call_sites_total: sites.len() as u64,
                call_sites_updated: updated,
                // No per-dependency verification is recorded for a
                // manifest diff; zero is honest, usages block.
                call_sites_verified: 0,
                unverified_usages: unverified,
                rollback_pin: format!(
                    "{name} = \"{from_version}\" ({file} at HEAD {})",
                    head_rev(&inputs.root)
                ),
                tests_passed: inputs.tests_passed as u64,
                tests_total: (inputs.tests_passed + inputs.tests_failed) as u64,
            });
        }
        for name in head.keys() {
            if !current.contains_key(name) {
                notes.push(format!(
                    "{name} removed from {file} since HEAD — removal, not a migration; call sites must be gone, not verified here"
                ));
            }
        }
    }

    let mut lines = vec![harness::panel_header(
        "dependency migration verification (UE-537)",
        &[
            ("planned", recorded),
            ("manifests", manifests_found.len()),
            ("migrations audited", migrations.len()),
        ],
    )];
    if manifests_found.is_empty() {
        lines.push(
            "no Cargo.toml or package.json at the workspace root — manifest diff unavailable"
                .into(),
        );
    } else {
        lines.push(format!("manifests on disk: {}", manifests_found.join(", ")));
    }
    if truncated {
        lines.push("source scan truncated — call-site counts are a lower bound".into());
    }
    if migrations.is_empty() {
        lines.extend(harness::empty_state(
            "dependency migrations",
            &ledger_path,
            "a version change in Cargo.toml/package.json vs HEAD, or record_dependency_migration from whoever plans an upgrade",
        ));
    } else {
        lines.extend(dependency_migration_verification_lines(&migrations));
        lines.push(
            "manifest-diff rows: call sites are lexical file mentions; verified=0 until a planned-migration record carries verification; test counts are the last whole-suite run, not per-dependency proof"
                .into(),
        );
    }
    lines.extend(notes);
    lines.push(ledger_note(
        &ledger_path,
        &ledger,
        "migration planning records breaking changes, call-site verification and the rollback pin via record_dependency_migration",
    ));
    lines
}

// ---------- UE-538 provider failover audit ----------

fn failover_from_row(row: &Value) -> ProviderFailover {
    ProviderFailover {
        request: s(row, "request"),
        configured_providers: str_list(row, "configured_providers"),
        attempted_providers: str_list(row, "attempted_providers"),
        failed_providers: str_list(row, "failed_providers"),
        failure_causes: str_list(row, "failure_causes"),
        succeeded_provider: s(row, "succeeded_provider"),
        cost_cents: u(row, "cost_cents"),
        budget_cents: u(row, "budget_cents"),
        latency_ms: u(row, "latency_ms"),
        latency_budget_ms: u(row, "latency_budget_ms"),
    }
}

/// Writer for the router: one record per request's failover chain,
/// in attempt order, causes aligned with failed providers.
pub fn record_provider_failover(root: &Path, event: &ProviderFailover) -> Result<(), String> {
    harness::append_jsonl(
        &provider_failovers_path(root),
        &json!({
            "request": event.request,
            "configured_providers": event.configured_providers,
            "attempted_providers": event.attempted_providers,
            "failed_providers": event.failed_providers,
            "failure_causes": event.failure_causes,
            "succeeded_provider": event.succeeded_provider,
            "cost_cents": event.cost_cents,
            "budget_cents": event.budget_cents,
            "latency_ms": event.latency_ms,
            "latency_budget_ms": event.latency_budget_ms,
            "ts": harness::now_unix(),
        }),
    )
}

/// Group provider-outcome rows that carry a `request` id into
/// failover chains, in ledger order. Rows without a request id are
/// counted, never grouped by guesswork. Pure.
pub fn failovers_from_outcomes(
    rows: &[Value],
    configured: &[String],
    budget_cents: u64,
    latency_budget_ms: u64,
) -> (Vec<ProviderFailover>, usize) {
    let mut order: Vec<String> = Vec::new();
    let mut by_request: BTreeMap<String, ProviderFailover> = BTreeMap::new();
    let mut ungrouped = 0usize;
    for row in rows {
        let request = s(row, "request");
        let provider = s(row, "provider");
        if request.trim().is_empty() || provider.trim().is_empty() {
            ungrouped += 1;
            continue;
        }
        if !by_request.contains_key(&request) {
            order.push(request.clone());
            by_request.insert(
                request.clone(),
                ProviderFailover {
                    request: request.clone(),
                    configured_providers: configured.to_vec(),
                    attempted_providers: Vec::new(),
                    failed_providers: Vec::new(),
                    failure_causes: Vec::new(),
                    succeeded_provider: String::new(),
                    cost_cents: 0,
                    budget_cents,
                    latency_ms: 0,
                    latency_budget_ms,
                },
            );
        }
        let event = by_request.get_mut(&request).expect("inserted above");
        event.attempted_providers.push(provider.clone());
        event.cost_cents += row
            .get("cost_cents")
            .and_then(Value::as_f64)
            .map(|c| c.max(0.0) as u64)
            .unwrap_or_else(|| u(row, "cost_cents"));
        event.latency_ms += u(row, "latency_ms");
        if b(row, "accepted") {
            event.succeeded_provider = provider;
        } else {
            event.failed_providers.push(provider);
            let cause = {
                let cause = s(row, "cause");
                if cause.trim().is_empty() {
                    s(row, "error")
                } else {
                    cause
                }
            };
            event.failure_causes.push(if cause.trim().is_empty() {
                "cause unrecorded".into()
            } else {
                cause
            });
        }
    }
    (
        order
            .into_iter()
            .filter_map(|request| by_request.remove(&request))
            .collect(),
        ungrouped,
    )
}

/// UE-538: provider failover audit — recorded failover chains plus
/// chains grouped from the provider-outcomes ledger, against the
/// providers actually configured right now (primary + enabled
/// sub-agent profiles) and the budget settings. The trace's model
/// routing / error counts are shown as live context; a request that
/// errored while a configured provider was never tried is flagged
/// by the engine, by name.
pub fn provider_failover_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let configured: Vec<String> = inputs
        .providers
        .iter()
        .map(|p| format!("{} ({}/{})", p.name, p.provider, p.model))
        .collect();
    let ledger_path = provider_failovers_path(&inputs.root);
    let ledger = harness::read_jsonl(&ledger_path);
    let mut events: Vec<ProviderFailover> = ledger.values.iter().map(failover_from_row).collect();
    let recorded = events.len();

    let outcomes_path = super::ai_live_orchestration::provider_outcomes_path(&inputs.root);
    let outcomes = harness::read_jsonl(&outcomes_path);
    let (grouped, ungrouped) = failovers_from_outcomes(
        &outcomes.values,
        &configured,
        inputs.policy.budget_cost_cents,
        inputs.policy.budget_wall_secs.saturating_mul(1_000),
    );
    let known_requests: BTreeSet<String> = events.iter().map(|e| e.request.clone()).collect();
    events.extend(
        grouped
            .into_iter()
            .filter(|e| !known_requests.contains(&e.request)),
    );

    let routed = inputs
        .trace
        .iter()
        .filter(|e| e.kind == TraceEventKind::ModelRouted)
        .count();
    let errors = inputs
        .trace
        .iter()
        .filter(|e| e.kind == TraceEventKind::Error)
        .count();

    let mut lines = vec![harness::panel_header(
        "provider failover audit (UE-538)",
        &[
            ("configured providers", configured.len()),
            ("recorded chains", recorded),
            ("requests audited", events.len()),
        ],
    )];
    if configured.is_empty() {
        lines.push("no providers configured in live inputs — try-all is unverifiable".into());
    } else {
        lines.push(format!("configured now: {}", configured.join(", ")));
    }
    lines.push(format!(
        "live trace: {routed} model-routing event(s), {errors} error(s), {} dropped",
        inputs.trace_dropped
    ));
    if ungrouped > 0 {
        lines.push(format!(
            "{ungrouped} provider-outcome row(s) carry no request id — counted, not grouped into chains by guesswork"
        ));
    }
    if events.is_empty() {
        lines.extend(harness::empty_state(
            "provider failover chains",
            &ledger_path,
            "the router recording each request's attempted chain via record_provider_failover, or provider outcomes carrying a request id",
        ));
    } else {
        lines.extend(provider_failover_lines(&events));
    }
    lines.push(ledger_note(
        &ledger_path,
        &ledger,
        "the router records attempted/failed providers and causes per request via record_provider_failover",
    ));
    lines.push(ledger_note(
        &outcomes_path,
        &outcomes,
        "finished turns record provider outcomes (request/provider/accepted/latency/cost)",
    ));
    lines
}

// ---------- UE-539 build warning feed audit ----------

/// Package/crate name from a Cargo.toml `[package]` section. Pure.
pub fn cargo_package_name(text: &str) -> Option<String> {
    let mut in_package = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if in_package {
            if let Some(rest) = line.strip_prefix("name") {
                if let Some((_, value)) = rest.split_once('=') {
                    let name = value.trim().trim_matches('"').to_string();
                    if !name.is_empty() {
                        return Some(name);
                    }
                }
            }
        }
    }
    None
}

/// Group parsed warnings into per-file feeds. `known` is the
/// previous snapshot's `file|message` set; dead-code warnings are
/// the ones whose message says so. Pure.
pub fn warning_feeds_from(
    warnings: &[(String, String)], // (file, rendered warning)
    known: &BTreeSet<String>,
    crate_name: &str,
    age_minutes: u64,
) -> Vec<WarningFeed> {
    let mut by_file: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (file, warning) in warnings {
        by_file
            .entry(file.clone())
            .or_default()
            .push(warning.clone());
    }
    by_file
        .into_iter()
        .map(|(file, mut file_warnings)| {
            file_warnings.sort();
            file_warnings.dedup();
            let known_warnings: Vec<String> = file_warnings
                .iter()
                .filter(|w| known.contains(&format!("{file}|{w}")))
                .cloned()
                .collect();
            let dead_code_warnings: Vec<String> = file_warnings
                .iter()
                .filter(|w| {
                    let lower = w.to_ascii_lowercase();
                    lower.contains("never used") || lower.contains("dead_code")
                })
                .cloned()
                .collect();
            WarningFeed {
                job: "task output + warnings ledger".into(),
                crate_name: crate_name.to_string(),
                file,
                warnings: file_warnings,
                known_warnings,
                dead_code_warnings,
                age_minutes,
                freshness_budget_minutes: WARNING_FEED_FRESHNESS_MINUTES,
            }
        })
        .collect()
}

/// UE-539: build warning feed audit — warnings parsed from recent
/// task output plus the persisted warnings ledger, grouped per
/// file, diffed against the previous feed snapshot (new vs known),
/// dead-code routed by name, freshness gated on the ledger's real
/// mtime (task output carries no timestamp, so a feed with no
/// ledger is treated as stale rather than fresh), and the stored
/// warning-budget ratchet shown beside the total. A corrupt budget
/// file is named and left untouched.
pub fn warning_feed_audit_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let warnings_ledger_path = super::ai_live_orchestration::warnings_path(&inputs.root);
    let warnings_ledger = harness::read_jsonl(&warnings_ledger_path);
    let mut raw: Vec<String> = inputs.task_output.clone();
    for row in &warnings_ledger.values {
        let message = s(row, "message");
        if message.trim().is_empty() {
            continue;
        }
        let path = s(row, "path");
        raw.push(if path.trim().is_empty() {
            format!("warning: {message}")
        } else {
            format!("warning: {message} --> {path}")
        });
    }
    let mut seen: BTreeSet<(String, usize, String, String)> = BTreeSet::new();
    let mut parsed: Vec<(String, String)> = Vec::new();
    for warning in parse_build_warnings(&raw.join("\n")) {
        let key = (
            warning.file.clone(),
            warning.line,
            warning.code.clone(),
            warning.message.clone(),
        );
        if seen.insert(key) {
            let file = if warning.file.trim().is_empty() {
                "build output".to_string()
            } else {
                warning.file.clone()
            };
            let rendered = if warning.code.trim().is_empty() {
                format!("{}:{}", warning.line, warning.message)
            } else {
                format!("{}:{} [{}]", warning.line, warning.message, warning.code)
            };
            parsed.push((file, rendered));
        }
    }
    parsed.sort();
    parsed.dedup();

    // Known set = previous feed snapshot; then record this feed
    // (deduped) so the next open can tell new from known.
    let feeds_path = warning_feeds_path(&inputs.root);
    let feeds_ledger = harness::read_jsonl(&feeds_path);
    let known: BTreeSet<String> = feeds_ledger
        .values
        .last()
        .map(|row| str_list(row, "warnings").into_iter().collect())
        .unwrap_or_default();
    let current_keys: Vec<String> = parsed
        .iter()
        .map(|(file, warning)| format!("{file}|{warning}"))
        .collect();

    // Feed age from the warnings ledger's mtime. Task output has no
    // timestamp: with no ledger the age is unknown and the feed is
    // gated stale (budget + 1) instead of claiming freshness.
    let (age_minutes, age_note) = match std::fs::metadata(&warnings_ledger_path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
    {
        Some(modified) => (
            harness::now_unix().saturating_sub(modified.as_secs()) / 60,
            "feed age from warnings-ledger mtime".to_string(),
        ),
        None => (
            WARNING_FEED_FRESHNESS_MINUTES + 1,
            "feed age unknown (task output carries no timestamp, no warnings ledger) — gated stale, freshness not claimed"
                .to_string(),
        ),
    };

    let crate_name = std::fs::read_to_string(inputs.root.join("Cargo.toml"))
        .ok()
        .and_then(|text| cargo_package_name(&text))
        .unwrap_or_else(|| {
            inputs
                .root
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "workspace".into())
        });
    let feeds = warning_feeds_from(&parsed, &known, &crate_name, age_minutes);

    let mut lines = vec![harness::panel_header(
        "build warning feed audit (UE-539)",
        &[
            ("warnings", parsed.len()),
            ("files", feeds.len()),
            ("known from last snapshot", known.len()),
        ],
    )];
    // Stored ratchet beside the live total; never rewritten here.
    let budget_path = super::ai_live_orchestration::warning_budget_path(&inputs.root);
    match std::fs::read_to_string(&budget_path) {
        Ok(text) => match serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.get("budget").and_then(Value::as_u64))
        {
            Some(budget) => lines.push(format!(
                "stored warning budget {budget} (UE-459 ratchet, {}) vs {} current warning(s)",
                budget_path.display(),
                parsed.len()
            )),
            None => lines.push(format!(
                "warning budget {} is corrupt/unparseable — named, left untouched, no budget claimed",
                budget_path.display()
            )),
        },
        Err(_) => lines.push(format!(
            "no stored warning budget at {} yet — open the warning-budget governor to establish the ratchet",
            budget_path.display()
        )),
    }
    lines.push(age_note);
    if feeds.is_empty() {
        lines.extend(harness::empty_state(
            "build warnings",
            &warnings_ledger_path,
            "a build/task run whose output carries warnings, recorded to the warnings ledger",
        ));
        lines.push(
            "a clean feed is reported as clean — no warnings are fabricated to fill the panel"
                .into(),
        );
    } else {
        lines.extend(warning_feed_lines(&feeds));
    }
    let hash = harness::fnv1a_hex(&current_keys.join("\n"));
    lines.push(append_deduped(
        &feeds_path,
        &json!({
            "hash": hash,
            "ts": harness::now_unix(),
            "warnings": current_keys,
        }),
        "warning feed snapshot",
    ));
    lines.push(ledger_note(
        &warnings_ledger_path,
        &warnings_ledger,
        "build runs record warnings (path/message) here",
    ));
    lines.push(ledger_note(
        &feeds_path,
        &feeds_ledger,
        "panel opens snapshot the feed so new vs known is a real diff",
    ));
    lines
}

// ---------- UE-540 settings legacy-key feed ----------

/// Walk a settings value against the default shape, collecting
/// key paths the current schema does not know. Arrays are checked
/// against the default's first element when one exists; a key whose
/// value is an object is reported once, not per leaf. Pure.
pub fn unknown_key_paths(value: &Value, shape: &Value, prefix: &str, out: &mut Vec<String>) {
    match (value, shape) {
        (Value::Object(map), Value::Object(shape_map)) => {
            for (key, child) in map {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                match shape_map.get(key) {
                    Some(child_shape) => unknown_key_paths(child, child_shape, &path, out),
                    None => out.push(path),
                }
            }
        }
        (Value::Array(items), Value::Array(shape_items)) => {
            if let Some(first) = shape_items.first() {
                for item in items {
                    unknown_key_paths(item, first, prefix, out);
                }
            }
        }
        _ => {}
    }
}

/// Classify the legacy keys in one parsed settings file against the
/// default shape and the loader's known renames/removals
/// (`config::preferences`: provider `onnx` canonicalizes to
/// `local`, the removed `opencode` backend is dropped, files below
/// version 5 migrate). Pure over the two values.
pub fn classify_legacy_keys(value: &Value, shape: &Value, source_file: &str) -> Vec<LegacySetting> {
    let mut out: Vec<LegacySetting> = Vec::new();
    let mut unknown = Vec::new();
    unknown_key_paths(value, shape, "", &mut unknown);
    for key in unknown {
        out.push(LegacySetting {
            key,
            status: "unknown".into(),
            replacement_key: String::new(),
            migration_applied: false,
            // The key still sits in the source file untouched; the
            // loader merges known keys over defaults and ignores it.
            // It is preserved until a save rewrites the file — named
            // here so that loss is never silent.
            value_preserved: true,
            is_noop: false,
            source_file: source_file.to_string(),
            seen_count: 1,
        });
    }
    // Known renames/removals wherever an agent config sits: the
    // primary `agent` and each `sub_agents[i].agent`.
    let mut agents: Vec<(String, &Value)> = Vec::new();
    if let Some(agent) = value.get("agent") {
        agents.push(("agent".into(), agent));
    }
    if let Some(profiles) = value.get("sub_agents").and_then(Value::as_array) {
        for (i, profile) in profiles.iter().enumerate() {
            if let Some(agent) = profile.get("agent") {
                agents.push((format!("sub_agents[{i}].agent"), agent));
            }
        }
    }
    for (prefix, agent) in agents {
        if s(agent, "provider").trim().eq_ignore_ascii_case("onnx") {
            out.push(LegacySetting {
                key: format!("{prefix}.provider (onnx)"),
                status: "renamed".into(),
                replacement_key: format!("{prefix}.provider (local)"),
                migration_applied: true,
                value_preserved: true,
                is_noop: false,
                source_file: source_file.to_string(),
                seen_count: 1,
            });
        }
        if s(agent, "backend").trim().eq_ignore_ascii_case("opencode") {
            out.push(LegacySetting {
                key: format!("{prefix}.backend (opencode)"),
                status: "removed".into(),
                replacement_key: String::new(),
                migration_applied: false,
                value_preserved: false,
                // The removed backend does nothing on load; flag it
                // for deletion rather than silent retention.
                is_noop: true,
                source_file: source_file.to_string(),
                seen_count: 1,
            });
        }
    }
    match value.get("version").and_then(Value::as_u64) {
        Some(version) if version < 5 => out.push(LegacySetting {
            key: format!("version ({version})"),
            status: "renamed".into(),
            replacement_key: "version (5)".into(),
            migration_applied: true,
            value_preserved: true,
            is_noop: false,
            source_file: source_file.to_string(),
            seen_count: 1,
        }),
        None => out.push(LegacySetting {
            key: "version (missing, legacy schema)".into(),
            status: "renamed".into(),
            replacement_key: "version (5)".into(),
            migration_applied: true,
            value_preserved: true,
            is_noop: false,
            source_file: source_file.to_string(),
            seen_count: 1,
        }),
        _ => {}
    }
    out
}

/// UE-540: settings legacy-key feed — every key in the real
/// settings files the current schema does not know, plus the
/// loader's known renames/removals, classified by the engine.
/// Files are read, never rewritten; an unparseable file is named
/// and left untouched; a missing file is an honest absence.
pub fn legacy_key_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let shape = serde_json::to_value(crate::config::Preferences::default()).unwrap_or(Value::Null);
    let mut by_key: BTreeMap<String, LegacySetting> = BTreeMap::new();
    let mut notes: Vec<String> = Vec::new();
    let mut files_read = 0usize;
    for path in &inputs.settings_files {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(_) => {
                notes.push(format!("settings file {} absent", path.display()));
                continue;
            }
        };
        let value: Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(e) => {
                notes.push(format!(
                    "settings file {} is not valid JSON ({e}) — left untouched, keys not read from it",
                    path.display()
                ));
                continue;
            }
        };
        files_read += 1;
        for setting in classify_legacy_keys(&value, &shape, &path.display().to_string()) {
            match by_key.get_mut(&setting.key) {
                Some(existing) => {
                    existing.seen_count += 1;
                    notes.push(format!(
                        "legacy key {} also in {} — aggregated, first source kept",
                        setting.key, setting.source_file
                    ));
                }
                None => {
                    by_key.insert(setting.key.clone(), setting);
                }
            }
        }
    }
    let settings: Vec<LegacySetting> = by_key.into_values().collect();
    let mut lines = vec![harness::panel_header(
        "settings legacy-key feed (UE-540)",
        &[
            ("settings files read", files_read),
            ("legacy keys", settings.len()),
            (
                "known AI setting rows",
                inputs
                    .settings_rows
                    .len()
                    .max(inputs.default_settings_rows.len()),
            ),
        ],
    )];
    if files_read == 0 {
        lines.push("no readable settings file — nothing to classify; defaults are in force".into());
        for path in &inputs.settings_files {
            lines.push(format!("  would read: {}", path.display()));
        }
    } else {
        lines.extend(legacy_key_lines(&settings));
        lines.push(
            "unknown keys are preserved in their source file until a settings save rewrites it — this panel never rewrites settings"
                .into(),
        );
    }
    lines.extend(notes);
    lines
}

// ---------- UE-531 capability drift quarantine ----------

/// Engine tool entry `name|authority|schema_hash`. Draft authority
/// is write-class (same mapping as `ai_live_mcp::tool_effect`).
pub fn capability_entry(name: &str, authority: Authority, schema: &str) -> String {
    let label = match authority {
        Authority::Read => "read",
        Authority::Draft | Authority::Write => "write",
        Authority::Execute => "execute",
        Authority::Delegate => "delegate",
        Authority::Payment => "payment",
    };
    format!("{name}|{label}|{}", harness::fnv1a_hex(schema))
}

/// UE-531: capability drift quarantine — the sealed schema baseline
/// (per server, with its real age) diffed against the tools the hub
/// currently advertises. The baseline file records no approver, so
/// `approved_by` stays empty (engine quarantines an unapproved
/// baseline) unless the approvals ledger names one — a panel open
/// never manufactures that approval, and never re-seals the
/// baseline over drift. Disabled servers are off the agent surface
/// and excluded from the latest snapshot, counted in the notes.
pub fn capability_drift_lines_live(inputs: &LiveInputs, hub: &Hub) -> Vec<String> {
    let approvals_path = capability_approvals_path(&inputs.root);
    let approvals = harness::read_jsonl(&approvals_path);
    let approver: BTreeMap<String, String> = approvals
        .values
        .iter()
        .filter(|row| !s(row, "server").trim().is_empty())
        .map(|row| (s(row, "server"), s(row, "approved_by")))
        .collect();

    let now_day = harness::now_unix() / 86_400;
    let mut snapshots: Vec<CapabilitySnapshot> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    match ai_live_mcp::read_baseline(&inputs.root) {
        BaselineState::Missing => notes.push(format!(
            "no sealed schema baseline at {} — advertised write-or-stronger tools quarantine until a baseline is approved",
            ai_live_mcp::baseline_path(&inputs.root).display()
        )),
        BaselineState::Corrupt { reason, size_bytes } => notes.push(format!(
            "schema baseline {} is corrupt ({reason}, {size_bytes} bytes) — named, left untouched, treated as no baseline",
            ai_live_mcp::baseline_path(&inputs.root).display()
        )),
        BaselineState::Present {
            tools,
            age_secs,
            checksum,
            ..
        } => {
            let mut by_server: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for tool in &tools {
                // The baseline stores params, not authority or
                // descriptions; authority is re-classified from the
                // tool name alone and labeled as such below.
                let authority =
                    classify_tool_authority(&tool.server, &tool.tool, "").authority;
                by_server.entry(tool.server.clone()).or_default().push(
                    capability_entry(&tool.tool, authority, &tool.params.join(",")),
                );
            }
            notes.push(format!(
                "sealed baseline checksum {checksum}, {} tool(s) over {} server(s); baseline authority re-classified from tool names (baseline stores params only)",
                tools.len(),
                by_server.len()
            ));
            for (server, entries) in by_server {
                snapshots.push(CapabilitySnapshot {
                    approved_by: approver.get(&server).cloned().unwrap_or_default(),
                    server,
                    is_baseline: true,
                    captured_day: now_day.saturating_sub(age_secs / 86_400),
                    tools: entries,
                });
            }
        }
    }

    let mut disabled = 0usize;
    let mut latest_rows: Vec<Value> = Vec::new();
    for server in &hub.servers {
        if !server.enabled {
            disabled += 1;
            continue;
        }
        let entries: Vec<String> = server
            .tools
            .iter()
            .map(|tool| {
                let authority =
                    classify_tool_authority(&server.name, &tool.name, &tool.description).authority;
                let schema = tool
                    .arg_names
                    .iter()
                    .map(|arg| {
                        if tool.required_args.iter().any(|r| r == arg) {
                            format!("{arg}!")
                        } else {
                            arg.clone()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                capability_entry(&tool.name, authority, &schema)
            })
            .collect();
        latest_rows.push(json!({"server": server.name, "tools": entries}));
        snapshots.push(CapabilitySnapshot {
            server: server.name.clone(),
            is_baseline: false,
            captured_day: now_day,
            approved_by: String::new(),
            tools: entries,
        });
    }
    if disabled > 0 {
        notes.push(format!(
            "{disabled} disabled server(s) excluded from the latest snapshot (off the agent surface)"
        ));
    }

    let mut lines = vec![harness::panel_header(
        "MCP capability drift quarantine (UE-531)",
        &[
            ("hub servers", hub.servers.len()),
            ("snapshots", snapshots.len()),
            ("approvals recorded", approver.len()),
        ],
    )];
    if snapshots.is_empty() {
        lines.extend(harness::empty_state(
            "capability snapshots",
            &ai_live_mcp::baseline_path(&inputs.root),
            "MCP servers discovered in config advertising tools, plus a sealed baseline from the snapshot panel",
        ));
    } else {
        lines.extend(capability_drift_lines(&snapshots));
    }
    if !latest_rows.is_empty() {
        let hash = harness::fnv1a_hex(&serde_json::to_string(&latest_rows).unwrap_or_default());
        lines.push(append_deduped(
            &capability_snapshots_path(&inputs.root),
            &json!({"hash": hash, "ts": harness::now_unix(), "servers": latest_rows}),
            "advertised capability snapshot (observation, not approval)",
        ));
    }
    lines.extend(notes);
    lines.push(ledger_note(
        &approvals_path,
        &approvals,
        "whoever obtains Michael's baseline approval records {server, approved_by} here; panel opens never write it",
    ));
    lines
}

// ---------- UE-603 stall-clock integrity ----------

/// Approval-wait milliseconds per agent from the trace: each
/// `PermissionRequested` paired with the next grant/deny for the
/// same agent; an unanswered request counts to the agent's last
/// trace event and is flagged in the returned open count. Pure.
pub fn approval_waits(trace: &[super::agent_trace::TraceEvent]) -> BTreeMap<String, (u64, usize)> {
    let mut waits: BTreeMap<String, (u64, usize)> = BTreeMap::new();
    let mut pending: BTreeMap<String, u64> = BTreeMap::new();
    let mut last_seen: BTreeMap<String, u64> = BTreeMap::new();
    for event in trace {
        last_seen.insert(event.agent_id.clone(), event.unix_ms);
        match event.kind {
            TraceEventKind::PermissionRequested => {
                pending
                    .entry(event.agent_id.clone())
                    .or_insert(event.unix_ms);
            }
            TraceEventKind::PermissionGranted | TraceEventKind::PermissionDenied => {
                if let Some(started) = pending.remove(&event.agent_id) {
                    waits.entry(event.agent_id.clone()).or_default().0 +=
                        event.unix_ms.saturating_sub(started);
                }
            }
            _ => {}
        }
    }
    for (agent, started) in pending {
        let entry = waits.entry(agent.clone()).or_default();
        entry.0 += last_seen
            .get(&agent)
            .copied()
            .unwrap_or(started)
            .saturating_sub(started);
        entry.1 += 1;
    }
    waits
}

/// Writer for stall-clock audits recorded by the supervision path.
pub fn record_stall_clock(root: &Path, record: &StallClock) -> Result<(), String> {
    harness::append_jsonl(
        &stall_clock_path(root),
        &json!({
            "agent": record.agent,
            "heartbeat_resets_stall": record.heartbeat_resets_stall,
            "tool_only_stream_counts_progress": record.tool_only_stream_counts_progress,
            "cold_start_false_stall": record.cold_start_false_stall,
            "stall_threshold_ms": record.stall_threshold_ms,
            "task_deadline_ms": record.task_deadline_ms,
            "paused_for_approval_ms": record.paused_for_approval_ms,
            "approval_pause_excluded": record.approval_pause_excluded,
            "ts": harness::now_unix(),
        }),
    )
}

/// UE-603: stall-clock integrity — recorded audits plus a live
/// record per roster/trace agent. The boolean invariants are
/// code-verified properties of the supervision path, cited in the
/// panel (heartbeat/status never resets the clock, tool-call-only
/// streams count as progress, cold start measures from turn start,
/// approval waits are excluded); the quantities are live: stall
/// threshold and contract deadline from settings, approval-wait
/// milliseconds paired from the real trace. Observed progress gaps
/// beyond the threshold are named from the trace itself.
pub fn stall_clock_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let ledger_path = stall_clock_path(&inputs.root);
    let ledger = harness::read_jsonl(&ledger_path);
    let mut records: Vec<StallClock> = ledger
        .values
        .iter()
        .map(|row| StallClock {
            agent: s(row, "agent"),
            heartbeat_resets_stall: b(row, "heartbeat_resets_stall"),
            tool_only_stream_counts_progress: b(row, "tool_only_stream_counts_progress"),
            cold_start_false_stall: b(row, "cold_start_false_stall"),
            stall_threshold_ms: u(row, "stall_threshold_ms"),
            task_deadline_ms: u(row, "task_deadline_ms"),
            paused_for_approval_ms: u(row, "paused_for_approval_ms"),
            approval_pause_excluded: b(row, "approval_pause_excluded"),
        })
        .collect();
    let recorded = records.len();
    let recorded_agents: BTreeSet<String> = records.iter().map(|r| r.agent.clone()).collect();

    let waits = approval_waits(&inputs.trace);
    let mut agents: BTreeSet<String> = inputs.nodes.iter().map(|n| n.id.clone()).collect();
    agents.extend(inputs.trace.iter().map(|e| e.agent_id.clone()));
    if agents.is_empty() {
        if let Some(primary) = inputs.providers.first() {
            agents.insert(primary.name.clone());
        }
    }
    let threshold_ms = inputs.policy.stall_secs.saturating_mul(1_000);
    let deadline_ms = inputs.policy.contract_deadline_secs.saturating_mul(1_000);
    for agent in &agents {
        if recorded_agents.contains(agent) {
            continue;
        }
        records.push(StallClock {
            agent: agent.clone(),
            // Code-verified in src/agent.rs: on_update counts only
            // progress kinds (heartbeat-flagged updates excluded),
            // tool_call/tool_call_update are progress, idle_for()
            // measures from max(last_activity, turn_started), and
            // check_stall stands down while a permission is pending.
            heartbeat_resets_stall: false,
            tool_only_stream_counts_progress: true,
            cold_start_false_stall: false,
            stall_threshold_ms: threshold_ms,
            task_deadline_ms: deadline_ms,
            paused_for_approval_ms: waits.get(agent).map(|(ms, _)| *ms).unwrap_or(0),
            approval_pause_excluded: true,
        });
    }

    // Observed evidence: progress gaps beyond the threshold inside
    // an open turn, and tool-only turns, straight from the trace.
    let mut gap_notes: Vec<String> = Vec::new();
    if threshold_ms > 0 {
        let mut last_progress: BTreeMap<String, u64> = BTreeMap::new();
        let mut in_turn: BTreeSet<String> = BTreeSet::new();
        for event in &inputs.trace {
            match event.kind {
                TraceEventKind::TurnStarted => {
                    in_turn.insert(event.agent_id.clone());
                    last_progress.insert(event.agent_id.clone(), event.unix_ms);
                }
                TraceEventKind::TurnEnded => {
                    in_turn.remove(&event.agent_id);
                }
                TraceEventKind::ReasoningSummary
                | TraceEventKind::ToolCall
                | TraceEventKind::ToolResult
                | TraceEventKind::VerificationStep
                | TraceEventKind::Delegation => {
                    if in_turn.contains(&event.agent_id) {
                        if let Some(prev) = last_progress.get(&event.agent_id) {
                            let gap = event.unix_ms.saturating_sub(*prev);
                            if gap > threshold_ms && gap_notes.len() < 5 {
                                gap_notes.push(format!(
                                    "observed: {} had a {}ms progress gap inside a turn (threshold {}ms)",
                                    event.agent_id, gap, threshold_ms
                                ));
                            }
                        }
                        last_progress.insert(event.agent_id.clone(), event.unix_ms);
                    }
                }
                _ => {}
            }
        }
    }
    let open_waits: usize = waits.values().map(|(_, open)| *open).sum();

    let mut lines = vec![harness::panel_header(
        "trajectory stall-clock integrity (UE-603)",
        &[
            ("agents", agents.len()),
            ("recorded audits", recorded),
            ("trace events", inputs.trace.len()),
        ],
    )];
    if inputs.policy.stall_secs == 0 {
        lines.push(
            "stall timeout is 0 in settings — stall heuristic disabled; threshold shown as 0, not invented"
                .into(),
        );
    }
    if !inputs.policy.trajectory_enabled {
        lines.push(
            "trajectory monitoring is off in settings — this audit is advisory until it is on"
                .into(),
        );
    }
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "stall-clock records",
            &ledger_path,
            "a configured provider/roster agent, or record_stall_clock from the supervision path",
        ));
    } else {
        lines.extend(stall_clock_lines(&records));
        lines.push(
            "live rows: invariants code-verified in src/agent.rs (progress kinds only, heartbeat excluded, idle from turn start, permission-pending stands down); threshold/deadline from settings; approval waits paired from the trace"
                .into(),
        );
    }
    if open_waits > 0 {
        lines.push(format!(
            "{open_waits} permission request(s) still unanswered in the trace — wait counted to the last trace event"
        ));
    }
    lines.extend(gap_notes);
    lines.push(ledger_note(
        &ledger_path,
        &ledger,
        "the supervision path records stall-clock audits via record_stall_clock",
    ));
    lines
}

// ---------- UE-604 context-pack staleness invalidation on edit ----------

/// UE-604: context-pack staleness guard — the latest compiled pack
/// and claim snapshot (context-packs/claims ledgers) audited
/// against the files as they are now: a claim whose pinned
/// revision no longer matches the file's current revision (same
/// FNV formula the compiler pins with) is stale; stale claims the
/// pack does not mark stale are the ones that would reach a
/// prompt. Open-buffer revisions and dirty state are listed live
/// so an edit since the snapshot is visible even before a recompile.
/// No pack yet is an honest empty state, never a fabricated pack.
pub fn context_staleness_guard_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let claims_path = super::ai_live_r37_context::claims_path(&inputs.root);
    let packs_path = super::ai_live_r37_context::packs_path(&inputs.root);
    let claims_ledger = harness::read_jsonl(&claims_path);
    let packs_ledger = harness::read_jsonl(&packs_path);
    let latest_claims = claims_ledger.values.last();
    let latest_pack = packs_ledger.values.last();

    let mut lines = vec![harness::panel_header(
        "context-pack staleness invalidation (UE-604)",
        &[
            ("open buffers", inputs.buffers.len()),
            (
                "dirty buffers",
                inputs.buffers.iter().filter(|buf| buf.dirty).count(),
            ),
            ("claim snapshots", claims_ledger.values.len()),
            ("packs", packs_ledger.values.len()),
        ],
    )];
    for buf in &inputs.buffers {
        if !buf.path.is_empty() {
            lines.push(format!(
                "  buffer {} @v{}{}{}",
                buf.path,
                buf.version,
                if buf.dirty {
                    " (dirty — edited since load)"
                } else {
                    ""
                },
                if buf.active { " (active)" } else { "" }
            ));
        }
    }
    match changed_files(inputs) {
        Ok(files) if !files.is_empty() => lines.push(format!(
            "working tree: {} changed file(s) vs HEAD {} — claims pinned before these edits are stale until recompiled",
            files.len(),
            head_rev(&inputs.root)
        )),
        Ok(_) => {}
        Err(e) => lines.push(format!("git status unavailable ({e})")),
    }

    let (Some(claims_row), Some(pack_row)) = (latest_claims, latest_pack) else {
        lines.extend(harness::empty_state(
            "compiled context packs",
            &packs_path,
            "the context compiler (UE-404) recording a pack and claim snapshot",
        ));
        lines.push(ledger_note(
            &claims_path,
            &claims_ledger,
            "the context compiler pins claim revisions here",
        ));
        lines.push(ledger_note(
            &packs_path,
            &packs_ledger,
            "the context compiler records compiled packs here",
        ));
        return lines;
    };

    let claims = claims_row
        .get("claims")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let pack_claims = pack_row
        .get("claims")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let pack_stale: BTreeMap<String, bool> = pack_claims
        .iter()
        .map(|c| (s(c, "id"), b(c, "stale")))
        .collect();

    let mut file_claims = 0usize;
    let mut unlinked = 0usize;
    let mut stale_ids: Vec<String> = Vec::new();
    let mut stale_unmarked = 0usize;
    for claim in &claims {
        let file = s(claim, "file");
        if !(file.contains('.') || file.contains('/')) {
            continue;
        }
        file_claims += 1;
        let pinned = s(claim, "pinned_rev");
        if pinned.trim().is_empty() {
            unlinked += 1;
            continue;
        }
        // A dirty open buffer has moved past the on-disk revision
        // even when the file bytes still match the pin.
        let dirty_buffer = inputs
            .buffers
            .iter()
            .any(|buf| buf.path == file && buf.dirty);
        if dirty_buffer || pinned != file_rev(&inputs.root, &file) {
            let id = s(claim, "id");
            if !pack_stale.get(&id).copied().unwrap_or(false) {
                stale_unmarked += 1;
            }
            stale_ids.push(id);
        }
    }
    let provenance_kept = !pack_claims.is_empty()
        && pack_claims
            .iter()
            .all(|c| !s(c, "source").trim().is_empty());
    let snapshot_head = s(claims_row, "head");
    let current_head = head_rev(&inputs.root);
    let head_moved = !snapshot_head.trim().is_empty() && snapshot_head != current_head;

    let record = ContextStaleness {
        pack: format!(
            "latest pack ({} claim(s), snapshot HEAD {})",
            pack_claims.len(),
            if snapshot_head.trim().is_empty() {
                "unknown".to_string()
            } else {
                snapshot_head.clone()
            }
        ),
        claims_linked_to_rev: file_claims > 0 && unlinked == 0,
        // Invalidation is wired when every stale claim is marked
        // stale in the pack (or none is stale); an unmarked stale
        // claim is exactly the edit that failed to invalidate.
        edit_invalidates: stale_unmarked == 0,
        stale_claims_in_prompt: stale_unmarked as u64,
        compression_provenance_kept: provenance_kept,
        branch_context_isolated: !head_moved,
    };
    lines.extend(context_staleness_lines(&[record]));
    if !stale_ids.is_empty() {
        lines.push(format!(
            "stale claim(s) vs current revisions: {}",
            stale_ids.join(", ")
        ));
    }
    if head_moved {
        lines.push(format!(
            "snapshot was pinned at HEAD {snapshot_head}, current HEAD is {current_head} — branch moved under the pack; recompile before prompting"
        ));
    }
    let hash = harness::fnv1a_hex(&format!(
        "{}|{}|{}",
        s(pack_row, "hash"),
        stale_ids.join(","),
        current_head
    ));
    lines.push(append_deduped(
        &context_staleness_path(&inputs.root),
        &json!({
            "hash": hash,
            "ts": harness::now_unix(),
            "pack": s(pack_row, "hash"),
            "stale_claims": stale_ids,
            "claims": claims.len(),
        }),
        "staleness guard audit",
    ));
    lines.push(ledger_note(
        &claims_path,
        &claims_ledger,
        "the context compiler pins claim revisions here",
    ));
    lines.push(ledger_note(
        &packs_path,
        &packs_ledger,
        "the context compiler records compiled packs here",
    ));
    lines
}

// ---------- tests (written, not run, per testing cadence) ----------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::agent_trace::TraceEvent;
    use crate::core::ai_live_orchestration::{LiveBuffer, LiveProvider, OrchestrationPolicy};

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "termed-r39-{name}-{}-{}",
            std::process::id(),
            harness::now_unix()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn inputs(root: PathBuf) -> LiveInputs {
        LiveInputs {
            root,
            buffers: Vec::new(),
            diagnostics: Vec::new(),
            nodes: Vec::new(),
            contracts: Vec::new(),
            trace: Vec::new(),
            trace_dropped: 0,
            memory: Vec::new(),
            transactions: Vec::new(),
            providers: Vec::new(),
            settings_rows: Vec::new(),
            default_settings_rows: Vec::new(),
            settings_files: Vec::new(),
            root_files: Vec::new(),
            task_output: Vec::new(),
            tests_passed: 0,
            tests_failed: 0,
            policy: OrchestrationPolicy {
                privacy_required: false,
                autonomy_label: "balanced".into(),
                verification_label: "standard".into(),
                independent_review: false,
                min_confidence: 0.7,
                budget_tokens: 2_000_000,
                budget_cost_cents: 1_000,
                budget_wall_secs: 3_600,
                trajectory_enabled: true,
                max_patch_oscillations: 3,
                max_steps_since_milestone: 25,
                max_repeated_observations: 3,
                budget_ask_fraction: 0.9,
                context_budget_chars: 60_000,
                contract_deadline_secs: 3_600,
                stall_secs: 150,
                verify_regression: true,
                verify_hidden: false,
                verify_property: false,
                verify_mutation: false,
                verify_static: true,
                verify_security: false,
            },
        }
    }

    #[test]
    fn diff_symbols_split_changed_and_removed_only() {
        let diff = "--- a/src/x.rs\n+++ b/src/x.rs\n-fn gone() {}\n+fn kept() {}\n-fn kept() {}\n context fn ignored() {}\n";
        let (changed, removed_only) = diff_symbols(diff);
        assert!(changed.contains("gone") && changed.contains("kept"));
        assert_eq!(removed_only.iter().collect::<Vec<_>>(), vec!["gone"]);
        assert!(mentions_symbol("call gone() now", "gone"));
        assert!(!mentions_symbol("begone()", "gone"));
    }

    #[test]
    fn discover_tests_finds_attribute_fns_only() {
        let mut sources = BTreeMap::new();
        sources.insert(
            "src/x.rs".to_string(),
            "#[test]\nfn alpha() {}\nfn helper() {}\n#[test]\n#[ignore]\nfn beta() {}\n"
                .to_string(),
        );
        let tests = discover_tests(&sources);
        let names: Vec<&str> = tests.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["alpha", "beta"]);
    }

    #[test]
    fn cargo_and_package_dependencies_parse_sections() {
        let cargo = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[dependencies]\nserde = \"1.0\"\nanyhow = { version = \"1.0\", features = [\"std\"] }\n\n[profile.release]\nlto = true\n";
        let deps = cargo_dependencies(cargo);
        assert_eq!(deps.get("serde").map(String::as_str), Some("1.0"));
        assert_eq!(deps.get("anyhow").map(String::as_str), Some("1.0"));
        assert!(!deps.contains_key("version") && !deps.contains_key("lto"));
        assert_eq!(cargo_package_name(cargo).as_deref(), Some("demo"));
        let pkg = package_dependencies(
            r#"{"dependencies":{"left-pad":"^1.0.0"},"devDependencies":{"vitest":"2.0.0"}}"#,
        );
        assert_eq!(pkg.len(), 2);
        assert_eq!(version_major("^1.2"), Some(1));
        assert_eq!(version_major(">=3.0"), Some(3));
        assert_eq!(version_major("workspace"), None);
    }

    #[test]
    fn failovers_group_by_request_and_count_ungrouped() {
        let rows = vec![
            json!({"request":"r1","provider":"a","accepted":false,"cause":"429 rate limited","latency_ms":10,"cost_cents":1}),
            json!({"request":"r1","provider":"b","accepted":true,"latency_ms":20,"cost_cents":2}),
            json!({"provider":"a","accepted":true}),
        ];
        let (events, ungrouped) =
            failovers_from_outcomes(&rows, &["a".into(), "b".into()], 100, 1_000);
        assert_eq!(ungrouped, 1);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].attempted_providers, vec!["a", "b"]);
        assert_eq!(events[0].failed_providers, vec!["a"]);
        assert_eq!(events[0].failure_causes, vec!["429 rate limited"]);
        assert_eq!(events[0].succeeded_provider, "b");
        assert_eq!(events[0].cost_cents, 3);
    }

    #[test]
    fn warning_feeds_diff_known_and_route_dead_code() {
        let warnings = vec![
            ("src/x.rs".into(), "1:function `dead` is never used".into()),
            ("src/x.rs".into(), "2:unused variable".into()),
        ];
        let known: BTreeSet<String> = ["src/x.rs|2:unused variable".to_string()]
            .into_iter()
            .collect();
        let feeds = warning_feeds_from(&warnings, &known, "demo", 5);
        assert_eq!(feeds.len(), 1);
        assert_eq!(feeds[0].known_warnings.len(), 1);
        assert_eq!(feeds[0].dead_code_warnings.len(), 1);
        assert_eq!(
            feeds[0].freshness_budget_minutes,
            WARNING_FEED_FRESHNESS_MINUTES
        );
    }

    #[test]
    fn legacy_keys_classify_unknown_renamed_removed() {
        let shape = json!({"version":5,"agent":{"provider":"local","backend":"builtin"},"sub_agents":[{"agent":{"provider":"auto"}}]});
        let value = json!({"version":3,"agent":{"provider":"onnx","backend":"opencode","mystery":true},"extra_top":1});
        let settings = classify_legacy_keys(&value, &shape, "settings.json");
        let by_status = |status: &str| {
            settings
                .iter()
                .filter(|s| s.status == status)
                .map(|s| s.key.as_str())
                .collect::<Vec<_>>()
        };
        assert!(by_status("unknown").contains(&"agent.mystery"));
        assert!(by_status("unknown").contains(&"extra_top"));
        assert!(by_status("renamed").iter().any(|k| k.contains("onnx")));
        assert!(
            by_status("renamed")
                .iter()
                .any(|k| k.contains("version (3)"))
        );
        assert!(by_status("removed").iter().any(|k| k.contains("opencode")));
        // A current file classifies clean.
        let clean = classify_legacy_keys(&shape, &shape, "settings.json");
        assert!(clean.is_empty(), "{clean:?}");
    }

    #[test]
    fn approval_waits_pair_requests_and_flag_open() {
        let event = |seq: u64, ms: u64, kind: TraceEventKind| TraceEvent {
            seq,
            unix_ms: ms,
            agent_id: "root".into(),
            kind,
            summary: String::new(),
            tool: None,
            tokens: 0,
            cost_cents: 0,
            latency_ms: 0,
        };
        let trace = vec![
            event(1, 1_000, TraceEventKind::PermissionRequested),
            event(2, 4_500, TraceEventKind::PermissionGranted),
            event(3, 5_000, TraceEventKind::PermissionRequested),
            event(4, 6_000, TraceEventKind::ToolCall),
        ];
        let waits = approval_waits(&trace);
        assert_eq!(waits.get("root"), Some(&(4_500, 1)));
    }

    #[test]
    fn capability_entry_maps_draft_to_write() {
        let entry = capability_entry("draft_reply", Authority::Draft, "to!");
        assert!(entry.starts_with("draft_reply|write|"), "{entry}");
        let read = capability_entry("search", Authority::Read, "q");
        assert!(read.starts_with("search|read|"), "{read}");
    }

    #[test]
    fn panels_are_honest_empty_without_stores() {
        let root = temp_root("empty");
        let mut live = inputs(root.clone());
        live.providers = vec![LiveProvider {
            name: "primary".into(),
            provider: "local".into(),
            model: "qwen".into(),
            read_only: false,
            private: true,
        }];
        let failover = provider_failover_lines_live(&live).join("\n");
        assert!(failover.contains("configured now: primary"), "{failover}");
        assert!(
            failover.contains("custody-provider-failovers.jsonl"),
            "{failover}"
        );
        let drift = capability_drift_lines_live(&live, &Hub::new(Vec::new())).join("\n");
        assert!(
            drift.contains("no capability snapshots") || drift.contains("No capability"),
            "{drift}"
        );
        let stall = stall_clock_lines_live(&live).join("\n");
        assert!(stall.contains("primary"), "{stall}");
        assert!(
            stall.contains("150000ms") || stall.contains("STALL CLOCK"),
            "{stall}"
        );
        let legacy = legacy_key_lines_live(&live).join("\n");
        assert!(legacy.contains("no readable settings file"), "{legacy}");
        let migration = dependency_migration_lines_live(&live).join("\n");
        assert!(
            migration.contains("custody-dependency-migrations.jsonl"),
            "{migration}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn staleness_guard_flags_dirty_buffer_claim() {
        let root = temp_root("stale");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/x.rs"), "fn x() {}\n").unwrap();
        let rev = file_rev(&root, "src/x.rs");
        harness::append_jsonl(
            &crate::core::ai_live_r37_context::claims_path(&root),
            &json!({"ts":1,"head":"","hash":"h1","claims":[
                {"id":"buffer:src/x.rs","file":"src/x.rs","text":"open buffer","source":"src/x.rs@v1","tokens":1,"value":0.5,"pinned_rev":rev}
            ]}),
        )
        .unwrap();
        harness::append_jsonl(
            &crate::core::ai_live_r37_context::packs_path(&root),
            &json!({"ts":1,"hash":"p1","budget_tokens":100,"claims":[
                {"id":"buffer:src/x.rs","text":"open buffer","source":"src/x.rs@v1","tokens":1,"stale":false}
            ]}),
        )
        .unwrap();
        let mut live = inputs(root.clone());
        live.buffers = vec![LiveBuffer {
            path: "src/x.rs".into(),
            dirty: true,
            version: 2,
            lines: 1,
            sel_start: 1,
            sel_end: 1,
            active: true,
            text: String::new(),
        }];
        let lines = context_staleness_guard_lines_live(&live).join("\n");
        assert!(lines.contains("STALE CLAIMS PROMPTED"), "{lines}");
        assert!(lines.contains("buffer:src/x.rs"), "{lines}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn warning_feed_snapshot_makes_second_open_known() {
        let root = temp_root("warnings");
        let mut live = inputs(root.clone());
        live.task_output = vec![
            "warning: function `dead` is never used".into(),
            "  --> src/x.rs:10:5".into(),
        ];
        let first = warning_feed_audit_lines_live(&live).join("\n");
        assert!(first.contains("1 new"), "{first}");
        let second = warning_feed_audit_lines_live(&live).join("\n");
        assert!(second.contains("0 new"), "{second}");
        assert!(second.contains("dead-code"), "{second}");
        let _ = std::fs::remove_dir_all(root);
    }
}
