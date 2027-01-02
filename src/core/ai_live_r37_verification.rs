//! UE round 37, packet A: live-input adapters for the verification
//! spines (UE-401, 406, 407, 421, 424, 448, 468, 488, 507, 526).
//! Their engines in ai_frontier / ai_orchestration / ai_synthesis /
//! ai_assurance / ai_governance / ai_stewardship / ai_custody were fed
//! fabricated or empty panels (an invented working-tree task with
//! literal "visible: regression suite" tests, `MutationReport::default()`,
//! `&[]` leakage/holdout/split/gate/runner inputs, a hardcoded 60s
//! mutation budget and 80% gate threshold, trajectory features that
//! were all zero except a diagnostic count); this module feeds them
//! from real state instead, reusing round 35's [`LiveInputs`]:
//!
//! - the git working tree (status, `diff HEAD -U0` added lines with
//!   real line numbers, HEAD rev, history with per-commit files);
//! - a capped lexical scan of tracked test files for real test names
//!   (tests in changed files = visible, tests elsewhere = held out);
//! - persisted ledgers under `<workspace>/.termed/`:
//!   `verification-foundry-tasks.jsonl` (minted tasks; opening the
//!   TaskFoundry panel records the current working-tree task once per
//!   distinct fingerprint), `verification-mutation-runs.jsonl`
//!   (executed mutant outcomes, written through
//!   [`record_mutation_run`]), `verification-mutation-plans.jsonl`
//!   (planner snapshots, recorded once per distinct plan);
//! - the live agent trace, edit transactions, diagnostics, dirty
//!   buffers and AI policy (verify_mutation / verify_hidden / budgets /
//!   trajectory thresholds actually change these panels' verdicts).
//!
//! Honesty rules match rounds 33-36: an absent ledger is an honest
//! empty state naming the path and what populates it; malformed lines
//! are counted; unknown quantities (budget fraction with no budget
//! configured, kill score before any mutant executes) are named
//! unknown, never dressed up as measured. Nothing here executes a
//! mutant, auto-applies an edit, or blocks acceptance by itself;
//! panels decide, Michael approves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::agent_trace::TraceEventKind;
use super::ai_assurance::{foundry_holdout_guard_lines, HoldoutTask};
use super::ai_custody::{mutation_runner_lines, MutantResult, MutationRun};
use super::ai_frontier::{
    FoundryTask as FrontierTask, MutationReport, TrajectoryFeatures, MUTATION_OPERATORS,
};
use super::ai_governance::{foundry_split_lines, FoundryTask as SplitTask};
use super::ai_live_harness::{
    append_jsonl, empty_state, fnv1a_hex, now_unix, panel_header, read_jsonl, store_path, JsonlRead,
};
use super::ai_live_orchestration::LiveInputs;
use super::ai_orchestration::{
    foundry_corpus, mutation_execution_lines, plan_mutants, HistoryCommit, MutantPlan,
};
use super::ai_stewardship::{mutation_gate_lines, Mutant};
use super::ai_synthesis::leakage_audit_lines;
use super::scm;

/// Holdout window: tasks/commits newer than this many days are the
/// temporal holdout. A named policy constant, stated on every panel
/// that uses it — not a measurement.
pub const HOLDOUT_WINDOW_DAYS: u64 = 7;
/// Mutation gate threshold when no mutation setting names one. The
/// panel says "default" whenever this is used.
pub const DEFAULT_MUTATION_THRESHOLD_PCT: u64 = 80;
/// Commits mined for the foundry corpus / split fallback.
pub const MAX_COMMITS: usize = 120;
/// Tracked test files scanned for real test names.
pub const MAX_TEST_FILES: usize = 200;
/// Changed lines seeded into the mutation planner.
pub const MAX_SEED_LINES: usize = 4_000;

// ---------- persisted ledgers (.termed/) ----------

pub fn foundry_tasks_path(root: &Path) -> PathBuf {
    store_path(root, "verification-foundry-tasks.jsonl")
}
pub fn mutation_runs_path(root: &Path) -> PathBuf {
    store_path(root, "verification-mutation-runs.jsonl")
}
pub fn mutation_plans_path(root: &Path) -> PathBuf {
    store_path(root, "verification-mutation-plans.jsonl")
}

/// Record one executed mutation run (the writer a mutation runner
/// records through; `results` outcomes: killed|survived|timeout|
/// error|equivalent). Panels never invent runs — this is the only
/// way a kill score becomes evidence.
pub fn record_mutation_run(root: &Path, run: &MutationRun) -> Result<(), String> {
    let results: Vec<Value> = run
        .results
        .iter()
        .map(|r| {
            serde_json::json!({
                "mutant": r.mutant, "file": r.file, "outcome": r.outcome,
            })
        })
        .collect();
    append_jsonl(
        &mutation_runs_path(root),
        &serde_json::json!({
            "run_id": run.run_id,
            "patch": run.patch,
            "changed_files": run.changed_files,
            "results": results,
            "recorded_unix": now_unix(),
        }),
    )
}

struct Ledger {
    rows: Vec<Value>,
    malformed: usize,
    present: bool,
}

fn read_ledger(path: &Path) -> Ledger {
    let read: JsonlRead = read_jsonl(path);
    let mut rows = Vec::new();
    let mut malformed = read.malformed;
    for v in read.values {
        if v.is_object() {
            rows.push(v);
        } else {
            malformed += 1;
        }
    }
    Ledger {
        rows,
        malformed,
        present: read.present,
    }
}

fn ledger_note(path: &Path, ledger: &Ledger, populates: &str) -> String {
    if !ledger.present {
        format!(
            "ledger {} absent — {populates}; nothing invented in its place",
            path.display()
        )
    } else if ledger.malformed > 0 {
        format!(
            "ledger {}: {} record(s), {} malformed line(s) counted, file left untouched",
            path.display(),
            ledger.rows.len(),
            ledger.malformed
        )
    } else {
        format!("ledger {}: {} record(s)", path.display(), ledger.rows.len())
    }
}

fn s(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}
fn b(row: &Value, key: &str) -> bool {
    row.get(key).and_then(Value::as_bool).unwrap_or(false)
}
fn u(row: &Value, key: &str) -> u64 {
    row.get(key).and_then(Value::as_u64).unwrap_or(0)
}
fn str_array(row: &Value, key: &str) -> Vec<String> {
    row.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn today_day() -> u64 {
    now_unix() / 86_400
}
fn cutoff_day() -> u64 {
    today_day().saturating_sub(HOLDOUT_WINDOW_DAYS)
}

// ---------- git live sources ----------

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|e| format!("git spawn: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("git {} failed", args.first().copied().unwrap_or(""))
        } else {
            err.chars().take(200).collect()
        })
    }
}

/// Changed paths from real `git status`, plus the error when git
/// cannot answer (named on the panel, never hidden as "clean").
fn changed_files(root: &Path) -> (Vec<String>, Option<String>) {
    match scm::status(root) {
        Ok(status) => (
            status
                .entries
                .iter()
                .filter(|e| !e.ignored())
                .map(|e| e.path.clone())
                .collect(),
            None,
        ),
        Err(e) => (Vec::new(), Some(e)),
    }
}

fn head_rev(root: &Path) -> Option<String> {
    git(root, &["rev-parse", "--short=12", "HEAD"])
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

/// Parse `git diff -U0` output into (file, 1-based line, added text).
/// Pure so the hunk arithmetic is testable without a repo.
pub fn parse_diff_added(diff: &str) -> Vec<(String, usize, String)> {
    let mut out = Vec::new();
    let mut file = String::new();
    let mut next_line = 0usize;
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("+++ b/") {
            file = rest.trim().to_string();
        } else if line.starts_with("@@") {
            // @@ -a,b +c,d @@ — added lines start at c.
            if let Some(plus) = line.split('+').nth(1) {
                let digits: String = plus.chars().take_while(|c| c.is_ascii_digit()).collect();
                next_line = digits.parse().unwrap_or(0);
            }
        } else if let Some(added) = line.strip_prefix('+') {
            if !file.is_empty() && next_line > 0 {
                out.push((file.clone(), next_line, added.to_string()));
            }
            next_line += 1;
        } else if line.starts_with(' ') && next_line > 0 {
            next_line += 1; // context line (absent under -U0, handled anyway)
        }
    }
    out
}

/// Seeds for the mutation planner: actually-added lines from
/// `git diff HEAD -U0`, plus lines of untracked files (no diff exists
/// for them yet). Returns (seeds, truncated_count, git_error).
fn changed_line_seeds(
    root: &Path,
    changed: &[String],
) -> (Vec<(String, usize, String)>, usize, Option<String>) {
    let mut seeds = Vec::new();
    let mut err = None;
    match git(root, &["diff", "HEAD", "-U0", "--no-color"]) {
        Ok(diff) => seeds.extend(parse_diff_added(&diff)),
        Err(e) => err = Some(e),
    }
    if let Ok(status) = scm::status(root) {
        for entry in status.entries.iter().filter(|e| e.untracked()) {
            if !changed.contains(&entry.path) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(root.join(&entry.path)) {
                for (i, line) in text.lines().enumerate().take(400) {
                    seeds.push((entry.path.clone(), i + 1, line.to_string()));
                }
            }
        }
    }
    let truncated = seeds.len().saturating_sub(MAX_SEED_LINES);
    seeds.truncate(MAX_SEED_LINES);
    (seeds, truncated, err)
}

/// Real history with per-commit files (`git log --name-only`).
fn commits(root: &Path, n: usize) -> Result<Vec<HistoryCommit>, String> {
    let count = format!("-n{n}");
    let text = git(
        root,
        &[
            "log",
            &count,
            "--format=commit%x1f%H%x1f%ct%x1f%s",
            "--name-only",
        ],
    )?;
    Ok(parse_commits(&text))
}

/// Pure parser for the `commits` git format above.
pub fn parse_commits(text: &str) -> Vec<HistoryCommit> {
    let mut out: Vec<HistoryCommit> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("commit\u{1f}") {
            let parts: Vec<&str> = rest.splitn(3, '\u{1f}').collect();
            if parts.len() == 3 {
                out.push(HistoryCommit {
                    rev: parts[0].to_string(),
                    subject: parts[2].to_string(),
                    files: Vec::new(),
                    day: parts[1].parse::<u64>().unwrap_or(0) / 86_400,
                });
            }
        } else if !line.trim().is_empty() {
            if let Some(last) = out.last_mut() {
                last.files.push(line.trim().to_string());
            }
        }
    }
    out
}

/// A commit is a foundry candidate when it looks like a fix or it
/// touched tests — the two shapes that yield an executable task with
/// validation. Everything else is counted and excluded, not mined.
pub fn is_foundry_candidate(c: &HistoryCommit) -> bool {
    let subj = c.subject.to_ascii_lowercase();
    let fix_like = ["fix", "bug", "repair", "regression", "hotfix"]
        .iter()
        .any(|w| subj.contains(w));
    let touches_tests = c.files.iter().any(|f| is_test_path(f));
    fix_like || touches_tests
}

fn is_test_path(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.contains("test") || p.contains("spec")
}

/// Extract real test names from source text (lexical): Rust
/// `#[test]`-annotated fns, `def test_*`, `fn test_*`. Pure.
pub fn extract_test_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut pending_test_attr = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("#[test") || t.starts_with("#[tokio::test") {
            pending_test_attr = true;
            continue;
        }
        let name = if let Some(rest) = t
            .strip_prefix("fn ")
            .or_else(|| t.strip_prefix("pub fn "))
            .or_else(|| t.strip_prefix("async fn "))
            .or_else(|| t.strip_prefix("pub async fn "))
        {
            rest.split('(').next().map(|n| n.trim().to_string())
        } else if let Some(rest) = t.strip_prefix("def ") {
            rest.split('(').next().map(|n| n.trim().to_string())
        } else {
            None
        };
        if let Some(name) = name {
            if pending_test_attr || name.starts_with("test_") || name.starts_with("test") {
                if !name.is_empty() {
                    names.push(name);
                }
            }
            pending_test_attr = false;
        } else if !t.starts_with("#[") && !t.is_empty() {
            pending_test_attr = false;
        }
    }
    names
}

struct TestScan {
    visible: Vec<String>,
    hidden: Vec<String>,
    files_scanned: usize,
    files_skipped: usize,
    error: Option<String>,
}

/// Visible tests = test fns in changed files (the agent can see
/// them); hidden = test fns in tracked test files the change does
/// not touch (held out from this change). Lexical, capped, counted.
fn scan_tests(root: &Path, changed: &BTreeSet<String>) -> TestScan {
    let mut scan = TestScan {
        visible: Vec::new(),
        hidden: Vec::new(),
        files_scanned: 0,
        files_skipped: 0,
        error: None,
    };
    let tracked = match git(root, &["ls-files"]) {
        Ok(t) => t,
        Err(e) => {
            scan.error = Some(e);
            return scan;
        }
    };
    for path in tracked.lines().map(str::trim).filter(|p| !p.is_empty()) {
        let in_changed = changed.contains(path);
        if !in_changed && !is_test_path(path) {
            continue;
        }
        if scan.files_scanned >= MAX_TEST_FILES {
            scan.files_skipped += 1;
            continue;
        }
        let Ok(text) = std::fs::read_to_string(root.join(path)) else {
            continue;
        };
        scan.files_scanned += 1;
        let names = extract_test_names(&text);
        if in_changed {
            scan.visible.extend(names);
        } else {
            scan.hidden.extend(names);
        }
    }
    scan.visible.sort();
    scan.visible.dedup();
    scan.hidden.sort();
    scan.hidden.dedup();
    // A name visible anywhere is not hidden anywhere.
    let visible: BTreeSet<&String> = scan.visible.iter().collect();
    scan.hidden.retain(|n| !visible.contains(n));
    scan
}

/// Identifiers a change introduces (fn/def/struct/enum/trait/class
/// names on added lines) — the fix identifiers leakage is measured
/// against. Pure.
pub fn introduced_identifiers(added: &[(String, usize, String)]) -> Vec<String> {
    let mut ids = BTreeSet::new();
    for (_, _, text) in added {
        let t = text.trim();
        for kw in [
            "pub fn ",
            "fn ",
            "def ",
            "pub struct ",
            "struct ",
            "pub enum ",
            "enum ",
            "pub trait ",
            "trait ",
            "class ",
        ] {
            if let Some(rest) = t.strip_prefix(kw) {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                if name.len() >= 4 {
                    ids.insert(name);
                }
                break;
            }
        }
    }
    ids.into_iter().collect()
}

// ---------- foundry tasks (ledger + derived working-tree task) ----------

struct FoundryRecord {
    id: String,
    base_rev: String,
    fix_rev: String,
    visible_tests: Vec<String>,
    hidden_tests: Vec<String>,
    issue_text: String,
    created_day: u64,
    split: String,
    visible: bool,
    leaked: Option<bool>,
    fingerprint: String,
}

fn foundry_records(ledger: &Ledger) -> Vec<FoundryRecord> {
    ledger
        .rows
        .iter()
        .filter(|r| !s(r, "id").is_empty())
        .map(|r| FoundryRecord {
            id: s(r, "id"),
            base_rev: s(r, "base_rev"),
            fix_rev: s(r, "fix_rev"),
            visible_tests: str_array(r, "visible_tests"),
            hidden_tests: str_array(r, "hidden_tests"),
            issue_text: s(r, "issue_text"),
            created_day: u(r, "created_day"),
            split: s(r, "split"),
            visible: b(r, "visible"),
            leaked: r.get("leaked").and_then(Value::as_bool),
            fingerprint: s(r, "fingerprint"),
        })
        .collect()
}

impl FoundryRecord {
    fn leaked(&self) -> bool {
        self.leaked.unwrap_or_else(|| {
            let hay = self.issue_text.to_ascii_lowercase();
            self.hidden_tests
                .iter()
                .any(|t| t.len() >= 4 && hay.contains(&t.to_ascii_lowercase()))
        })
    }
    fn split(&self, cutoff: u64) -> &'static str {
        match self.split.as_str() {
            "holdout" => "holdout",
            "train" | "visible" => "train",
            _ if self.created_day > cutoff => "holdout",
            _ => "train",
        }
    }
}

/// The working tree as a foundry task, derived from real state:
/// base = HEAD, fix = working tree, visible/hidden = scanned test
/// names, issue text = changed paths + diagnostics. None when the
/// tree is clean (or git cannot answer — the error is returned).
fn working_tree_task(
    inputs: &LiveInputs,
) -> (
    Option<FoundryRecord>,
    Vec<String>,
    Option<String>,
    Option<String>,
) {
    let (changed, err) = changed_files(&inputs.root);
    if changed.is_empty() {
        return (None, changed, err, None);
    }
    let changed_set: BTreeSet<String> = changed.iter().cloned().collect();
    let scan = scan_tests(&inputs.root, &changed_set);
    let mut issue = format!("changed files: {}", changed.join(", "));
    for d in inputs.diagnostics.iter().take(20) {
        issue.push_str(&format!("; {}:{} {}", d.file, d.line, d.message));
    }
    let base = head_rev(&inputs.root).unwrap_or_else(|| "unknown (no HEAD)".into());
    let fingerprint = fnv1a_hex(&format!(
        "{base}|{}|{}|{}",
        changed.join(","),
        scan.visible.join(","),
        scan.hidden.len()
    ));
    let scan_note = Some(format!(
        "test scan: {} file(s) scanned, {} beyond the {MAX_TEST_FILES}-file cap skipped{}",
        scan.files_scanned,
        scan.files_skipped,
        scan.error
            .as_ref()
            .map(|e| format!("; git ls-files unavailable: {e}"))
            .unwrap_or_default()
    ));
    let mut visible_tests = scan.visible;
    let mut hidden_tests = scan.hidden;
    visible_tests.truncate(500);
    hidden_tests.truncate(500);
    let record = FoundryRecord {
        id: format!("wt-{}", &fingerprint[..8]),
        base_rev: base,
        fix_rev: "working-tree".into(),
        visible_tests,
        hidden_tests,
        issue_text: issue,
        created_day: today_day(),
        split: "train".into(),
        visible: true,
        leaked: None,
        fingerprint,
    };
    (Some(record), changed, err, scan_note)
}

fn hidden_policy_line(inputs: &LiveInputs) -> Option<String> {
    (!inputs.policy.verify_hidden).then(|| {
        "policy verify_hidden=off: hidden validation is advisory here — \
         enable it in AI settings for the split to gate acceptance"
            .to_string()
    })
}

fn mutation_policy_line(inputs: &LiveInputs) -> Option<String> {
    (!inputs.policy.verify_mutation).then(|| {
        "policy verify_mutation=off: mutation evidence is advisory here — \
         enable it in AI settings for the gate to block acceptance"
            .to_string()
    })
}

// ---------- UE-401 TaskFoundry ----------

pub fn task_foundry_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = foundry_tasks_path(&inputs.root);
    let ledger = read_ledger(&path);
    let mut records = foundry_records(&ledger);
    let (derived, changed, git_err, scan_note) = working_tree_task(inputs);
    let mut lines = vec![panel_header(
        "TaskFoundry",
        &[
            ("recorded tasks", records.len()),
            ("changed files", changed.len()),
        ],
    )];
    if let Some(e) = &git_err {
        lines.push(format!(
            "git status unavailable: {e} — working-tree task unknown"
        ));
    }
    match derived {
        Some(task) => {
            let (seeds, _, _) = changed_line_seeds(&inputs.root, &changed);
            let fix_ids = introduced_identifiers(&seeds);
            let frontier = FrontierTask {
                id: task.id.clone(),
                base_rev: task.base_rev.clone(),
                fix_rev: task.fix_rev.clone(),
                visible_tests: task.visible_tests.clone(),
                hidden_tests: task.hidden_tests.clone(),
                issue_text: task.issue_text.clone(),
            };
            lines.extend(frontier.lines());
            lines.extend(frontier.leakage(&fix_ids).lines());
            lines.push(format!(
                "visible = test fns in changed files, hidden = test fns in untouched \
                 tracked test files (lexical scan); {} identifier(s) introduced by the change",
                fix_ids.len()
            ));
            // Recorder: mint this working-tree task once per fingerprint.
            if records.iter().any(|r| r.fingerprint == task.fingerprint) {
                lines.push("working-tree task already recorded at this fingerprint".into());
            } else {
                let value = serde_json::json!({
                    "id": task.id,
                    "base_rev": task.base_rev,
                    "fix_rev": task.fix_rev,
                    "visible_tests": task.visible_tests,
                    "hidden_tests": task.hidden_tests,
                    "issue_text": task.issue_text,
                    "created_day": task.created_day,
                    "split": "train",
                    "visible": true,
                    "leaked": task.leaked(),
                    "fingerprint": task.fingerprint,
                    "recorded_unix": now_unix(),
                });
                match append_jsonl(&path, &value) {
                    Ok(()) => {
                        lines.push(format!("recorded task {} in {}", task.id, path.display()));
                        records.push(task);
                    }
                    Err(e) => lines.push(format!("could not record task: {e}")),
                }
            }
        }
        None if git_err.is_none() => {
            lines.push(
                "working tree clean — no working-tree task to mint; recorded tasks below".into(),
            );
        }
        None => {}
    }
    for r in records.iter().rev().take(8) {
        lines.push(format!(
            "  {} base {} -> fix {} · {} visible / {} hidden test(s) · day {} · split {}{}",
            r.id,
            r.base_rev,
            r.fix_rev,
            r.visible_tests.len(),
            r.hidden_tests.len(),
            r.created_day,
            r.split(cutoff_day()),
            if r.leaked() { " · LEAKED" } else { "" }
        ));
    }
    if let Some(n) = scan_note {
        lines.push(n);
    }
    if let Some(l) = hidden_policy_line(inputs) {
        lines.push(l);
    }
    lines.push(ledger_note(
        &path,
        &ledger,
        "opening this panel mints the working-tree task; task runners append minted tasks",
    ));
    lines
}

// ---------- mutation runs (shared by UE-406/507/526) ----------

fn mutation_runs(ledger: &Ledger) -> Vec<MutationRun> {
    ledger
        .rows
        .iter()
        .filter(|r| !s(r, "run_id").is_empty())
        .map(|r| MutationRun {
            run_id: s(r, "run_id"),
            patch: s(r, "patch"),
            changed_files: str_array(r, "changed_files"),
            results: r
                .get("results")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|x| MutantResult {
                            mutant: s(x, "mutant"),
                            file: s(x, "file"),
                            outcome: s(x, "outcome"),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect()
}

/// Latest outcome per mutant id across runs (later runs win), as
/// (file, outcome). Pure.
pub fn latest_mutant_outcomes(runs: &[MutationRun]) -> BTreeMap<String, (String, String)> {
    let mut latest = BTreeMap::new();
    for run in runs {
        for r in &run.results {
            if !r.mutant.is_empty() {
                latest.insert(
                    r.mutant.clone(),
                    (r.file.clone(), r.outcome.trim().to_ascii_lowercase()),
                );
            }
        }
    }
    latest
}

fn planned_mutants(inputs: &LiveInputs) -> (Vec<MutantPlan>, Vec<String>, usize, Option<String>) {
    let (changed, err) = changed_files(&inputs.root);
    let (seeds, truncated, diff_err) = changed_line_seeds(&inputs.root, &changed);
    (plan_mutants(&seeds), changed, truncated, err.or(diff_err))
}

/// Gate threshold from a mutation setting when one names a percent;
/// otherwise the named default. Returns (pct, source). Pure over rows.
pub fn mutation_threshold(inputs: &LiveInputs) -> (u64, String) {
    for row in &inputs.settings_rows {
        let hay = format!("{} {}", row.id, row.label).to_ascii_lowercase();
        if hay.contains("mutation") {
            let digits: String = row
                .value
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(pct) = digits.parse::<u64>() {
                if (1..=100).contains(&pct) {
                    return (pct, format!("setting {}", row.id));
                }
            }
        }
    }
    (
        DEFAULT_MUTATION_THRESHOLD_PCT,
        "default (no mutation-threshold setting)".into(),
    )
}

// ---------- UE-406 mutation adequacy ----------

pub fn mutation_adequacy_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = mutation_runs_path(&inputs.root);
    let ledger = read_ledger(&path);
    let runs = mutation_runs(&ledger);
    let latest = latest_mutant_outcomes(&runs);
    let mut report = MutationReport {
        mutants: latest.len(),
        killed: 0,
        survivors: Vec::new(),
        equivalent_suspected: 0,
    };
    for (id, (file, outcome)) in &latest {
        match outcome.as_str() {
            "killed" | "timeout" => report.killed += 1,
            "survived" => report.survivors.push(format!("{id} ({file})")),
            "equivalent" => report.equivalent_suspected += 1,
            _ => {}
        }
    }
    let (plans, changed, _, git_err) = planned_mutants(inputs);
    let mut lines = vec![panel_header(
        "Mutation adequacy",
        &[
            ("runs", runs.len()),
            ("mutants executed", latest.len()),
            ("planned from changed lines", plans.len()),
            ("changed files", changed.len()),
        ],
    )];
    if latest.is_empty() {
        lines.push(
            "no mutants executed yet — kill score unknown, earned by execution, never assumed"
                .into(),
        );
    } else {
        lines.extend(report.lines());
    }
    lines.push(format!("operators: {}", MUTATION_OPERATORS.join(", ")));
    if let Some(e) = git_err {
        lines.push(format!(
            "git unavailable: {e} — planned-mutant count unknown"
        ));
    }
    if let Some(l) = mutation_policy_line(inputs) {
        lines.push(l);
    }
    lines.push(ledger_note(
        &path,
        &ledger,
        "a mutation runner records executed outcomes via record_mutation_run",
    ));
    lines
}

// ---------- UE-421 mutation execution planner ----------

pub fn mutation_execution_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (changed, status_err) = changed_files(&inputs.root);
    let (seeds, truncated, diff_err) = changed_line_seeds(&inputs.root, &changed);
    let plans = plan_mutants(&seeds);
    // Budget from policy wall-clock; 0 = unset, so schedule everything
    // planned and say the budget is unknown rather than inventing 60s.
    let wall = inputs.policy.budget_wall_secs;
    let (budget_ms, budget_note) = if wall > 0 {
        (
            wall.saturating_mul(1000),
            format!("budget from AI settings: {wall}s wall clock"),
        )
    } else {
        (
            plans.iter().map(|p| p.est_ms).sum::<u64>().max(1),
            "no wall-clock budget configured — every planned mutant scheduled, budget unknown"
                .to_string(),
        )
    };
    let mut lines = vec![panel_header(
        "Mutation execution planner",
        &[
            ("changed files", changed.len()),
            ("changed lines seeded", seeds.len()),
            ("mutants planned", plans.len()),
        ],
    )];
    lines.extend(mutation_execution_lines(&plans, budget_ms));
    lines.push(budget_note);
    if truncated > 0 {
        lines.push(format!(
            "{truncated} changed line(s) beyond the {MAX_SEED_LINES}-line seed cap not planned"
        ));
    }
    if let Some(e) = status_err.or(diff_err) {
        lines.push(format!("git unavailable: {e} — seeds may be incomplete"));
    }
    // Recorder: snapshot the plan once per distinct fingerprint.
    if !plans.is_empty() {
        let path = mutation_plans_path(&inputs.root);
        let ledger = read_ledger(&path);
        let fingerprint = fnv1a_hex(
            &plans
                .iter()
                .map(|p| format!("{}:{}:{}", p.file, p.line, p.operator))
                .collect::<Vec<_>>()
                .join("|"),
        );
        if ledger
            .rows
            .iter()
            .any(|r| s(r, "fingerprint") == fingerprint)
        {
            lines.push("this plan already recorded at this fingerprint".into());
        } else {
            let value = serde_json::json!({
                "fingerprint": fingerprint,
                "changed_files": changed,
                "mutants": plans.iter().map(|p| serde_json::json!({
                    "file": p.file, "line": p.line, "operator": p.operator,
                    "original": p.original, "mutated": p.mutated, "est_ms": p.est_ms,
                })).collect::<Vec<_>>(),
                "budget_ms": budget_ms,
                "recorded_unix": now_unix(),
            });
            match append_jsonl(&path, &value) {
                Ok(()) => lines.push(format!("plan recorded in {}", path.display())),
                Err(e) => lines.push(format!("could not record plan: {e}")),
            }
        }
        lines.push(ledger_note(
            &path,
            &ledger,
            "opening this panel records each distinct plan",
        ));
    }
    if let Some(l) = mutation_policy_line(inputs) {
        lines.push(l);
    }
    lines
}

// ---------- UE-424 foundry corpus ----------

pub fn foundry_corpus_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let mut lines = Vec::new();
    match commits(&inputs.root, MAX_COMMITS) {
        Ok(all) => {
            let candidates: Vec<HistoryCommit> = all
                .iter()
                .filter(|c| is_foundry_candidate(*c))
                .cloned()
                .collect();
            let excluded = all.len() - candidates.len();
            let holdout_after = candidates
                .iter()
                .map(|c| c.day)
                .max()
                .unwrap_or_else(today_day)
                .saturating_sub(HOLDOUT_WINDOW_DAYS);
            lines.push(panel_header(
                "TaskFoundry corpus",
                &[
                    ("commits examined", all.len()),
                    ("fix/test candidates", candidates.len()),
                    ("excluded", excluded),
                ],
            ));
            if candidates.is_empty() {
                lines.push(format!(
                    "no fix-like or test-touching commits in the last {MAX_COMMITS} — \
                     corpus empty, nothing mined"
                ));
            } else {
                lines.extend(foundry_corpus(&candidates, holdout_after));
                lines.push(format!(
                    "holdout = candidates newer than day {holdout_after} \
                     ({HOLDOUT_WINDOW_DAYS}-day window, named policy); per-commit files are real"
                ));
            }
        }
        Err(e) => {
            lines.push(format!("git log unavailable: {e} — corpus unknown"));
            lines.extend(empty_state(
                "foundry corpus",
                &foundry_tasks_path(&inputs.root),
                "git history in a repository workspace",
            ));
        }
    }
    if let Some(l) = hidden_policy_line(inputs) {
        lines.push(l);
    }
    lines
}

// ---------- UE-448 leakage audit ----------

pub fn leakage_audit_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = foundry_tasks_path(&inputs.root);
    let ledger = read_ledger(&path);
    let mut records = foundry_records(&ledger);
    let (derived, _, git_err, scan_note) = working_tree_task(inputs);
    if let Some(task) = derived {
        if !records.iter().any(|r| r.fingerprint == task.fingerprint) {
            records.push(task);
        }
    }
    let mut lines = vec![panel_header(
        "TaskFoundry leakage audit",
        &[("tasks audited", records.len())],
    )];
    if records.is_empty() {
        lines
            .push("no foundry tasks recorded and no working-tree change to derive one from".into());
        lines.extend(empty_state(
            "leakage audit",
            &path,
            "the TaskFoundry panel minting tasks, or a task runner appending them",
        ));
    }
    for r in records.iter().rev().take(6) {
        lines.push(format!(
            "task {} ({} hidden identifier(s)):",
            r.id,
            r.hidden_tests.len()
        ));
        lines.extend(
            leakage_audit_lines(&r.issue_text, &r.hidden_tests)
                .into_iter()
                .map(|l| format!("  {l}")),
        );
    }
    if records.len() > 6 {
        lines.push(format!("… {} older task(s) not shown", records.len() - 6));
    }
    if let Some(e) = git_err {
        lines.push(format!(
            "git status unavailable: {e} — working-tree task unknown"
        ));
    }
    if let Some(n) = scan_note {
        lines.push(n);
    }
    if let Some(l) = hidden_policy_line(inputs) {
        lines.push(l);
    }
    lines.push(ledger_note(
        &path,
        &ledger,
        "the TaskFoundry panel mints tasks; runners append minted tasks",
    ));
    lines
}

// ---------- UE-468 holdout guard / UE-488 temporal split ----------

/// Corpus-derived fallback tasks when no minted tasks are recorded:
/// fix/test commits split by the holdout window, subject as visible
/// text, hidden ids unknown (empty — named on the panel).
fn corpus_tasks(inputs: &LiveInputs) -> Result<Vec<FoundryRecord>, String> {
    let cutoff = cutoff_day();
    Ok(commits(&inputs.root, MAX_COMMITS)?
        .into_iter()
        .filter(is_foundry_candidate)
        .map(|c| FoundryRecord {
            id: c.rev.chars().take(8).collect(),
            base_rev: String::new(),
            fix_rev: c.rev.clone(),
            visible_tests: Vec::new(),
            hidden_tests: Vec::new(),
            issue_text: c.subject.clone(),
            created_day: c.day,
            split: if c.day > cutoff { "holdout" } else { "train" }.into(),
            visible: c.day <= cutoff,
            leaked: Some(false),
            fingerprint: String::new(),
        })
        .collect())
}

fn guard_split_records(
    inputs: &LiveInputs,
) -> (Vec<FoundryRecord>, Ledger, PathBuf, Option<String>) {
    let path = foundry_tasks_path(&inputs.root);
    let ledger = read_ledger(&path);
    let records = foundry_records(&ledger);
    if !records.is_empty() {
        return (records, ledger, path, None);
    }
    match corpus_tasks(inputs) {
        Ok(tasks) => (
            tasks,
            ledger,
            path,
            Some(
                "no minted tasks recorded — derived from fix/test commits in git history; \
                 hidden identifiers unknown for derived tasks, leakage check vacuous for them"
                    .into(),
            ),
        ),
        Err(e) => (
            Vec::new(),
            ledger,
            path,
            Some(format!("git log unavailable: {e} — no tasks derivable")),
        ),
    }
}

pub fn foundry_holdout_guard_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (records, ledger, path, note) = guard_split_records(inputs);
    let cutoff = cutoff_day();
    let tasks: Vec<HoldoutTask> = records
        .iter()
        .map(|r| HoldoutTask {
            id: r.id.clone(),
            created_day: r.created_day as i64,
            split: r.split(cutoff),
            visible_text: r.issue_text.clone(),
            hidden_ids: r.hidden_tests.clone(),
        })
        .collect();
    let mut lines = vec![panel_header(
        "TaskFoundry holdout guard",
        &[("tasks", tasks.len())],
    )];
    lines.extend(foundry_holdout_guard_lines(&tasks, cutoff as i64));
    lines.push(format!(
        "cutoff day {cutoff} = today minus {HOLDOUT_WINDOW_DAYS} days (named policy)"
    ));
    if let Some(n) = note {
        lines.push(n);
    }
    if let Some(l) = hidden_policy_line(inputs) {
        lines.push(l);
    }
    lines.push(ledger_note(
        &path,
        &ledger,
        "the TaskFoundry panel mints tasks; runners append minted tasks",
    ));
    lines
}

pub fn foundry_split_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (records, ledger, path, note) = guard_split_records(inputs);
    let cutoff = cutoff_day();
    let tasks: Vec<SplitTask> = records
        .iter()
        .map(|r| SplitTask {
            id: r.id.clone(),
            created_day: r.created_day,
            visible: r.visible,
            leaked: r.leaked(),
        })
        .collect();
    let mut lines = vec![panel_header(
        "TaskFoundry temporal split",
        &[("tasks", tasks.len())],
    )];
    lines.extend(foundry_split_lines(&tasks, cutoff));
    lines.push(format!(
        "cutoff day {cutoff} = today minus {HOLDOUT_WINDOW_DAYS} days (named policy)"
    ));
    if let Some(n) = note {
        lines.push(n);
    }
    if let Some(l) = hidden_policy_line(inputs) {
        lines.push(l);
    }
    lines.push(ledger_note(
        &path,
        &ledger,
        "the TaskFoundry panel mints tasks; runners append minted tasks",
    ));
    lines
}

// ---------- UE-507 mutation gate ----------

pub fn mutation_gate_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = mutation_runs_path(&inputs.root);
    let ledger = read_ledger(&path);
    let runs = mutation_runs(&ledger);
    let latest = latest_mutant_outcomes(&runs);
    let (changed, git_err) = changed_files(&inputs.root);
    let changed_set: BTreeSet<&str> = changed.iter().map(String::as_str).collect();
    let mutants: Vec<Mutant> = latest
        .iter()
        .map(|(id, (file, outcome))| Mutant {
            id: id.clone(),
            file: file.clone(),
            status: outcome.clone(),
            in_changed_code: changed_set.contains(file.as_str()),
        })
        .collect();
    let (threshold, threshold_source) = mutation_threshold(inputs);
    let mut lines = vec![panel_header(
        "Mutation adequacy gate",
        &[
            ("runs", runs.len()),
            ("mutants with outcomes", mutants.len()),
            ("changed files", changed.len()),
        ],
    )];
    lines.extend(mutation_gate_lines(&mutants, threshold));
    lines.push(format!("threshold {threshold}% from {threshold_source}"));
    if mutants.is_empty() {
        let (plans, _, _, _) = planned_mutants(inputs);
        lines.push(format!(
            "{} mutant(s) planned from current changed lines, none executed — \
             gate has no evidence and cannot pass",
            plans.len()
        ));
    }
    if let Some(e) = git_err {
        lines.push(format!(
            "git status unavailable: {e} — in-changed-code flags unknown"
        ));
    }
    if let Some(l) = mutation_policy_line(inputs) {
        lines.push(l);
    }
    lines.push(ledger_note(
        &path,
        &ledger,
        "a mutation runner records executed outcomes via record_mutation_run",
    ));
    lines
}

// ---------- UE-526 mutation runner feed ----------

pub fn mutation_runner_feed_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = mutation_runs_path(&inputs.root);
    let ledger = read_ledger(&path);
    let runs = mutation_runs(&ledger);
    // The runner engine audits killed/survived/timeout/error; equivalent
    // mutants are excluded from its feed and counted here instead of
    // being misreported as unclassified.
    let mut equivalent = 0usize;
    let feed: Vec<MutationRun> = runs
        .iter()
        .map(|run| MutationRun {
            run_id: run.run_id.clone(),
            patch: run.patch.clone(),
            changed_files: run.changed_files.clone(),
            results: run
                .results
                .iter()
                .filter(|r| {
                    let eq = r.outcome.trim().eq_ignore_ascii_case("equivalent");
                    if eq {
                        equivalent += 1;
                    }
                    !eq
                })
                .cloned()
                .collect(),
        })
        .collect();
    let (plans, changed, _, git_err) = planned_mutants(inputs);
    let mut lines = vec![panel_header(
        "Mutation runner feed",
        &[
            ("runs recorded", runs.len()),
            ("changed files now", changed.len()),
            ("mutants planned now", plans.len()),
        ],
    )];
    lines.extend(mutation_runner_lines(&feed));
    if equivalent > 0 {
        lines.push(format!(
            "{equivalent} equivalent mutant(s) excluded from the feed score, counted here"
        ));
    }
    if runs.is_empty() && !changed.is_empty() {
        let mut per_file: BTreeMap<&str, usize> = BTreeMap::new();
        for p in &plans {
            *per_file.entry(p.file.as_str()).or_default() += 1;
        }
        lines.push(format!(
            "feed expectation for the current change: {} changed file(s), {} planned mutant(s) \
             across {} file(s) — changed files with no planned mutants: {}",
            changed.len(),
            plans.len(),
            per_file.len(),
            changed
                .iter()
                .filter(|f| !per_file.contains_key(f.as_str()))
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if let Some(e) = git_err {
        lines.push(format!("git unavailable: {e} — current change unknown"));
    }
    if let Some(l) = mutation_policy_line(inputs) {
        lines.push(l);
    }
    lines.push(ledger_note(
        &path,
        &ledger,
        "a mutation runner records executed outcomes via record_mutation_run",
    ));
    lines
}

// ---------- UE-407 failure early-warning ----------

/// Repeated-observation count: duplicates beyond the first occurrence
/// of each (kind, summary) pair in the trace. Pure over summaries.
pub fn repeated_observations(pairs: &[(String, String)]) -> u32 {
    let mut seen: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for (kind, summary) in pairs {
        if !summary.trim().is_empty() {
            *seen.entry((kind.as_str(), summary.as_str())).or_default() += 1;
        }
    }
    seen.values().map(|n| n.saturating_sub(1)).sum::<usize>() as u32
}

pub fn failure_warning_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let pairs: Vec<(String, String)> = inputs
        .trace
        .iter()
        .map(|e| (e.kind.label().to_string(), e.summary.clone()))
        .collect();
    let repeats = repeated_observations(&pairs);
    // Oscillation proxy, named as such: files reworked by more than one
    // edit transaction, plus trace events that revert/undo/roll back.
    let mut tx_per_file: BTreeMap<&str, usize> = BTreeMap::new();
    for tx in &inputs.transactions {
        for f in &tx.files {
            *tx_per_file.entry(f.as_str()).or_default() += 1;
        }
    }
    let reworked: usize = tx_per_file.values().map(|n| n.saturating_sub(1)).sum();
    let reverts = inputs
        .trace
        .iter()
        .filter(|e| {
            let s = e.summary.to_ascii_lowercase();
            s.contains("revert") || s.contains("undo") || s.contains("rollback")
        })
        .count();
    let oscillations = (reworked + reverts) as u32;
    let dirty = inputs.buffers.iter().filter(|buf| buf.dirty).count();
    let stale = (inputs.diagnostics.len() + dirty) as u32;
    let last_milestone = inputs.trace.iter().rposition(|e| {
        matches!(
            e.kind,
            TraceEventKind::VerificationStep | TraceEventKind::TurnEnded
        )
    });
    let steps_since = match last_milestone {
        Some(i) => inputs.trace.len() - i - 1,
        None => inputs.trace.len(),
    } as u32;
    let tokens: u64 = inputs.trace.iter().map(|e| e.tokens).sum();
    let cost: u64 = inputs.trace.iter().map(|e| e.cost_cents).sum();
    let (budget_fraction, budget_note) = if inputs.policy.budget_tokens > 0 {
        (
            tokens as f64 / inputs.policy.budget_tokens as f64,
            format!(
                "budget: {tokens}/{} tokens from trace vs AI settings",
                inputs.policy.budget_tokens
            ),
        )
    } else if inputs.policy.budget_cost_cents > 0 {
        (
            cost as f64 / inputs.policy.budget_cost_cents as f64,
            format!(
                "budget: {cost}/{} cents from trace vs AI settings",
                inputs.policy.budget_cost_cents
            ),
        )
    } else {
        (
            0.0,
            "budget fraction unknown — no token/cost budget configured in AI settings".into(),
        )
    };
    let features = TrajectoryFeatures {
        repeated_observations: repeats,
        patch_oscillations: oscillations,
        stale_context_items: stale,
        steps_since_milestone: steps_since,
        budget_fraction_used: budget_fraction,
    };
    let mut lines = vec![panel_header(
        "Failure early-warning",
        &[
            ("trace events", inputs.trace.len()),
            ("transactions", inputs.transactions.len()),
            ("diagnostics", inputs.diagnostics.len()),
            ("dirty buffers", dirty),
        ],
    )];
    lines.extend(features.lines());
    lines.push(format!(
        "signals measured: repeats = duplicate trace observations; oscillations = \
         {reworked} file rework(s) across transactions + {reverts} revert/undo trace event(s) \
         (proxy, named); stale = diagnostics + dirty buffers; steps since last \
         verification/turn-end milestone"
    ));
    lines.push(budget_note);
    // Policy thresholds actually gate the verdict.
    let p = &inputs.policy;
    let mut breaches = Vec::new();
    if repeats > p.max_repeated_observations {
        breaches.push(format!(
            "repeats {repeats} > max_repeated_observations {}",
            p.max_repeated_observations
        ));
    }
    if oscillations > p.max_patch_oscillations {
        breaches.push(format!(
            "oscillations {oscillations} > max_patch_oscillations {}",
            p.max_patch_oscillations
        ));
    }
    if steps_since > p.max_steps_since_milestone {
        breaches.push(format!(
            "steps since milestone {steps_since} > max_steps_since_milestone {}",
            p.max_steps_since_milestone
        ));
    }
    if budget_fraction > p.budget_ask_fraction && p.budget_ask_fraction > 0.0 {
        breaches.push(format!(
            "budget fraction {budget_fraction:.2} > budget_ask_fraction {:.2} — ask before continuing",
            p.budget_ask_fraction
        ));
    }
    if !breaches.is_empty() {
        lines.push(format!("policy breaches: {}", breaches.join("; ")));
    }
    if !p.trajectory_enabled {
        lines.push(
            "policy trajectory_enabled=off: risk shown for inspection only, \
             no intervention will be triggered"
                .into(),
        );
    }
    if inputs.trace.is_empty() {
        lines.push(
            "no agent trace yet — trajectory signals are zero because nothing ran, \
             not because the trajectory is healthy"
                .into(),
        );
    }
    if inputs.trace_dropped > 0 {
        lines.push(format!(
            "{} trace event(s) dropped before this panel — signals undercount",
            inputs.trace_dropped
        ));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_added_lines_carry_real_line_numbers() {
        let diff = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n\
                    @@ -10,2 +10,3 @@ fn f()\n context\n+added one\n+added two\n\
                    @@ -30 +32 @@\n+later\n";
        let added = parse_diff_added(diff);
        assert_eq!(
            added,
            vec![
                ("src/a.rs".into(), 11, "added one".into()),
                ("src/a.rs".into(), 12, "added two".into()),
                ("src/a.rs".into(), 32, "later".into()),
            ]
        );
    }

    #[test]
    fn test_names_come_from_attributes_and_test_prefixes() {
        let text = "#[test]\nfn kills_mutant() {}\nfn helper() {}\n\
                    #[tokio::test]\nasync fn async_case() {}\ndef test_python_case():\n    pass\n";
        assert_eq!(
            extract_test_names(text),
            vec!["kills_mutant", "async_case", "test_python_case"]
        );
    }

    #[test]
    fn introduced_identifiers_skip_short_names() {
        let added = vec![
            ("a.rs".into(), 1, "pub fn compute_total() {}".into()),
            ("a.rs".into(), 2, "fn go() {}".into()),
            ("a.rs".into(), 3, "struct LedgerRow;".into()),
        ];
        assert_eq!(
            introduced_identifiers(&added),
            vec!["LedgerRow", "compute_total"]
        );
    }

    #[test]
    fn commits_parse_with_files_and_candidate_filter() {
        let text =
            "commit\u{1f}abc123\u{1f}864000\u{1f}fix the parser\nsrc/a.rs\ntests/a_test.rs\n\
                    commit\u{1f}def456\u{1f}1728000\u{1f}docs tweak\nREADME.md\n";
        let parsed = parse_commits(text);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].day, 10);
        assert_eq!(parsed[0].files.len(), 2);
        assert!(is_foundry_candidate(&parsed[0]));
        assert!(!is_foundry_candidate(&parsed[1]));
    }

    #[test]
    fn latest_outcome_wins_across_runs() {
        let run = |id: &str, outcome: &str| MutationRun {
            run_id: id.into(),
            patch: "p".into(),
            changed_files: vec!["a.rs".into()],
            results: vec![MutantResult {
                mutant: "m1".into(),
                file: "a.rs".into(),
                outcome: outcome.into(),
            }],
        };
        let latest = latest_mutant_outcomes(&[run("r1", "survived"), run("r2", "Killed")]);
        assert_eq!(latest["m1"].1, "killed");
    }

    #[test]
    fn repeats_count_duplicates_beyond_first() {
        let pairs = vec![
            ("tool call".into(), "read a.rs".into()),
            ("tool call".into(), "read a.rs".into()),
            ("tool call".into(), "read a.rs".into()),
            ("reasoning".into(), "read a.rs".into()),
            ("tool call".into(), "".into()),
        ];
        assert_eq!(repeated_observations(&pairs), 2);
    }
}
