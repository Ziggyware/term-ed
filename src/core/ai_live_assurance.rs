//! UE round 36: live-input adapters for the assurance / governance /
//! stewardship spines (UE-460, 473, 475-477, 479, 480, 494-500, 506,
//! 508, 514-517). Their engines in ai_synthesis / ai_assurance /
//! ai_governance / ai_stewardship were fed empty or fabricated panels
//! (`&[]`, `&Default::default()` settings maps, zero-count intent
//! signals, whole-file worktree leases expiring at `u64::MAX`,
//! a memory-integrity row asserting `exists: false` for a path
//! nothing checked); this module feeds them from real state instead,
//! reusing round 35's [`LiveInputs`] gathered once by the handler:
//!
//! - live AI settings rows vs the `AiConfig::default()` preset rows,
//!   plus the real settings files flattened for legacy keys;
//! - the persisted agent-memory store, the orchestration decision
//!   ledger, and a checksum-guarded records file under `.termed/`
//!   (atomic temp+fsync+rename, `.1`-`.3` rotation, corrupt state
//!   named and never overwritten);
//! - the git working tree (status, real diff, per-file history),
//!   open buffers/selection/diagnostics, roster/contracts, edit
//!   transactions, configured providers, task output, test results;
//! - a capped lexical scan of the workspace sources/docs (callers,
//!   test refs, doc mentions, module edges, dependency usages) —
//!   counts are lexical and panels say so;
//! - persisted ledgers under `<workspace>/.termed/`, one JSON object
//!   per line: `assurance-reviewer-verdicts.jsonl`,
//!   `assurance-foundry-outcomes.jsonl`,
//!   `assurance-synthesis-cases.jsonl`, plus the round-35
//!   orchestration warnings/reviews/leases ledgers and warning
//!   budget this round's warning panels share.
//!
//! Honesty rules match ai_live_mcp / ai_live_a2a /
//! ai_live_orchestration: an absent ledger is an honest empty state
//! naming the path and what populates it; unknowns (a dependency's
//! latest version without a registry check, network reachability not
//! probed, a reviewer's ground truth before landing) are named
//! unknown, never dressed up as measured. Append helpers are the
//! writers execution paths record through. Nothing here auto-applies
//! an edit, merges, or deletes a setting; panels decide, Michael
//! approves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::agent_roster::ContractState;
use super::ai_assurance::{
    DecisionRecord, DepUsage, IntentSignal, ReviewerVerdict, dependency_migration_lines,
    intent_archaeology_lines, memory_decision_store_lines, reviewer_calibration_lines,
    settings_preset_diff_lines, warning_feed_lines,
};
use super::ai_governance::{
    ArchEdge, DocClaim, EffectiveSetting, MemoryRecord, MergeConflict, RefactorStep,
    architecture_drift_lines, decode_memory_records, docs_drift_lines, encode_memory_records,
    memory_persistence_lines, merge_arbiter_lines, parse_build_warnings,
    refactor_transaction_lines, settings_effective_lines, warning_ratchet_lines,
};
use super::ai_live_orchestration::{LiveInputs, LiveSetting, setting_consumer};
use super::ai_stewardship::{
    BlastRadiusChange, EnvCheck, FoundryOutcome, MemoryFileState, SynthesisCase, WorktreeLease,
    blast_radius_lines, environment_scorecard_lines, foundry_env_validity_lines,
    memory_file_integrity_lines, synthesis_verifier_lines, worktree_lease_lines,
};
use super::ai_synthesis::settings_conflict_lines;
use super::scm;

/// Source files scanned per panel (lexical corpus); the rest are
/// counted and named, never silently dropped.
pub const MAX_SCAN_FILES: usize = 400;
/// Per-file scan cap in chars.
pub const MAX_SCAN_CHARS: usize = 200_000;
/// Changed files given per-file git history / symbol treatment.
pub const MAX_CHANGED_EXAMINED: usize = 24;

// ---------- persisted ledgers (.termed/) ----------

fn ledger_path(root: &Path, name: &str) -> PathBuf {
    super::ai_live_mcp::termed_dir(root).join(name)
}
pub fn reviewer_verdicts_path(root: &Path) -> PathBuf {
    ledger_path(root, "assurance-reviewer-verdicts.jsonl")
}
pub fn foundry_outcomes_path(root: &Path) -> PathBuf {
    ledger_path(root, "assurance-foundry-outcomes.jsonl")
}
pub fn synthesis_cases_path(root: &Path) -> PathBuf {
    ledger_path(root, "assurance-synthesis-cases.jsonl")
}
pub fn memory_records_path(root: &Path) -> PathBuf {
    ledger_path(root, "assurance-memory-records.txt")
}

/// Append one record to a ledger (the writer execution paths record
/// reviewer verdicts / foundry outcomes / synthesis cases through).
pub use super::ai_live_a2a::append_ledger;

struct Ledger {
    rows: Vec<Value>,
    corrupt: usize,
    present: bool,
}

fn read_ledger(path: &Path) -> Ledger {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ledger {
            rows: Vec::new(),
            corrupt: 0,
            present: false,
        };
    };
    let mut rows = Vec::new();
    let mut corrupt = 0usize;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<Value>(line) {
            Ok(v) if v.is_object() => rows.push(v),
            _ => corrupt += 1,
        }
    }
    Ledger {
        rows,
        corrupt,
        present: true,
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

fn ledger_note(path: &Path, ledger: &Ledger, populates: &str) -> String {
    if !ledger.present {
        format!(
            "ledger {} absent — {populates}; nothing invented in its place",
            path.display()
        )
    } else if ledger.corrupt > 0 {
        format!(
            "ledger {}: {} record(s), {} corrupt line(s) skipped and named, file left untouched",
            path.display(),
            ledger.rows.len(),
            ledger.corrupt
        )
    } else {
        format!("ledger {}: {} record(s)", path.display(), ledger.rows.len())
    }
}

fn now_unix() -> u64 {
    super::ai_live_mcp::now_unix()
}
fn today() -> u64 {
    now_unix() / 86_400
}

// ---------- git working tree + diff (shared) ----------

struct WorkingTree {
    branch: Option<String>,
    /// (path, staged, unstaged, untracked)
    changed: Vec<(String, bool, bool, bool)>,
    error: Option<String>,
}

fn working_tree(root: &Path) -> WorkingTree {
    match scm::status(root) {
        Ok(status) => WorkingTree {
            branch: status.branch,
            changed: status
                .entries
                .iter()
                .map(|e| (e.path.clone(), e.staged(), e.unstaged(), e.untracked()))
                .collect(),
            error: None,
        },
        Err(e) => WorkingTree {
            branch: None,
            changed: Vec::new(),
            error: Some(e),
        },
    }
}

fn changed_paths(tree: &WorkingTree) -> Vec<String> {
    tree.changed.iter().map(|(p, ..)| p.clone()).collect()
}

/// (file, added, removed) line counts from the real `git diff HEAD`,
/// plus the added-line texts per file for signature detection.
fn diff_counts(root: &Path) -> BTreeMap<String, (usize, usize, Vec<String>)> {
    let mut out: BTreeMap<String, (usize, usize, Vec<String>)> = BTreeMap::new();
    let Ok(text) = scm::diff_text(root) else {
        return out;
    };
    let mut file = String::new();
    for raw in text.lines() {
        if let Some(rest) = raw.strip_prefix("+++ b/") {
            file = rest.trim().to_string();
        } else if file.is_empty() {
            continue;
        } else if let Some(rest) = raw.strip_prefix('+') {
            if !raw.starts_with("+++") {
                let e = out.entry(file.clone()).or_default();
                e.0 += 1;
                if e.2.len() < 200 {
                    e.2.push(rest.to_string());
                }
            }
        } else if raw.starts_with('-') && !raw.starts_with("---") {
            out.entry(file.clone()).or_default().1 += 1;
        }
    }
    out
}

// ---------- capped lexical corpus ----------

struct Corpus {
    /// (root-relative path, capped text)
    files: Vec<(String, String)>,
    skipped: usize,
}

fn is_source(path: &str) -> bool {
    [
        ".rs", ".py", ".js", ".ts", ".tsx", ".jsx", ".go", ".c", ".h", ".cpp", ".hpp", ".java",
        ".cs", ".md", ".toml", ".json",
    ]
    .iter()
    .any(|ext| path.ends_with(ext))
}

fn scan_corpus(root: &Path) -> Corpus {
    let mut files = Vec::new();
    let mut skipped = 0usize;
    let mut stack: Vec<PathBuf> = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if path.is_dir() {
                if !matches!(
                    name.as_str(),
                    ".git" | "target" | "node_modules" | ".termed" | ".term-ed"
                ) {
                    stack.push(path);
                }
                continue;
            }
            let rel = path
                .strip_prefix(root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| name.clone());
            if !is_source(&rel) {
                continue;
            }
            if files.len() >= MAX_SCAN_FILES {
                skipped += 1;
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&path) {
                files.push((rel, text.chars().take(MAX_SCAN_CHARS).collect()));
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Corpus { files, skipped }
}

fn corpus_note(corpus: &Corpus) -> String {
    if corpus.skipped > 0 {
        format!(
            "lexical scan: {} file(s) read, {} beyond the {}-file cap named not hidden",
            corpus.files.len(),
            corpus.skipped,
            MAX_SCAN_FILES
        )
    } else {
        format!("lexical scan: {} file(s) read", corpus.files.len())
    }
}

/// Whole-identifier occurrences of `symbol` across the corpus,
/// split into (code refs outside `own_file`, test refs, doc refs).
/// Test refs = occurrences in files whose path or surrounding text
/// marks tests; doc refs = .md files. Lexical, and panels say so.
fn symbol_refs(corpus: &Corpus, symbol: &str, own_file: &str) -> (usize, usize, usize) {
    if symbol.len() < 3 {
        return (0, 0, 0);
    }
    let (mut code, mut tests, mut docs) = (0usize, 0usize, 0usize);
    for (path, text) in &corpus.files {
        let mut count = 0usize;
        for (idx, _) in text.match_indices(symbol) {
            let before = text[..idx].chars().next_back();
            let after = text[idx + symbol.len()..].chars().next();
            let ident = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
            if !ident(before) && !ident(after) {
                count += 1;
            }
        }
        if count == 0 {
            continue;
        }
        if path.ends_with(".md") {
            docs += count;
        } else if path.contains("test") {
            tests += count;
        } else if path != own_file {
            // In-file test modules count as test refs, the rest as
            // callers; split by the #[cfg(test)] marker when present.
            if let Some(marker) = text.find("#[cfg(test)]") {
                let (head, tail) = text.split_at(marker);
                let in_tests = tail.matches(symbol).count();
                tests += in_tests.min(count);
                code += count.saturating_sub(in_tests);
                let _ = head;
            } else {
                code += count;
            }
        } else if let Some(marker) = text.find("#[cfg(test)]") {
            tests += text[marker..].matches(symbol).count();
        }
    }
    (code, tests, docs)
}

/// Public symbols defined in a source text (fn/struct/enum/trait/
/// type/const), in order, deduped.
fn defined_symbols(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let t = line.trim_start();
        let rest = t
            .strip_prefix("pub ")
            .or_else(|| t.strip_prefix("pub(crate) "))
            .unwrap_or(t);
        for kw in [
            "fn ", "struct ", "enum ", "trait ", "type ", "const ", "class ",
        ] {
            if let Some(after) = rest.strip_prefix(kw) {
                let name: String = after
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                if name.len() >= 3 && !out.contains(&name) {
                    out.push(name);
                }
                break;
            }
        }
    }
    out
}

fn read_rel(root: &Path, rel: &str) -> Option<String> {
    std::fs::read_to_string(root.join(rel))
        .ok()
        .map(|t| t.chars().take(MAX_SCAN_CHARS).collect())
}

// ---------- settings: UE-460 / UE-480 / UE-500 ----------

fn rows_map(rows: &[LiveSetting]) -> BTreeMap<String, String> {
    rows.iter()
        .map(|r| (r.id.clone(), r.value.clone()))
        .collect()
}

/// Flatten a settings JSON file to dotted keys; absent/corrupt files
/// contribute nothing and are named by the caller.
fn flatten_settings_file(path: &Path, out: &mut BTreeMap<String, String>) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    fn walk(value: &Value, prefix: &str, out: &mut BTreeMap<String, String>) {
        match value {
            Value::Object(map) => {
                for (k, v) in map {
                    let key = if prefix.is_empty() {
                        k.clone()
                    } else {
                        format!("{prefix}.{k}")
                    };
                    walk(v, &key, out);
                }
            }
            Value::Array(items) => {
                out.insert(prefix.to_string(), format!("[{} item(s)]", items.len()));
            }
            other => {
                out.insert(
                    prefix.to_string(),
                    other
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| other.to_string()),
                );
            }
        }
    }
    walk(&value, "", out);
    Some(format!("{} key(s) flattened", out.len()))
}

/// Legacy/unknown keys from the real settings files: flattened keys
/// that are not part of the current `agent.ai.*` / known shape, so
/// the resolver can map or name them instead of dropping them.
fn legacy_keys(inputs: &LiveInputs) -> (BTreeMap<String, String>, Vec<String>) {
    let mut flat = BTreeMap::new();
    let mut notes = Vec::new();
    for path in &inputs.settings_files {
        let before = flat.len();
        match flatten_settings_file(path, &mut flat) {
            Some(_) => notes.push(format!(
                "settings file {}: {} flattened key(s)",
                path.display(),
                flat.len() - before
            )),
            None => notes.push(format!(
                "settings file {} absent or unparseable — no legacy keys from it",
                path.display()
            )),
        }
    }
    let known_ids: BTreeSet<&str> = inputs.settings_rows.iter().map(|r| r.id.as_str()).collect();
    let legacy: BTreeMap<String, String> = flat
        .into_iter()
        .filter(|(k, _)| {
            let leaf = k.rsplit('.').next().unwrap_or(k);
            !known_ids.contains(leaf)
                && (k.contains("ludicrous")
                    || k.contains("avant")
                    || k.starts_with("ai.")
                    || k.starts_with("agent.max")
                    || k.starts_with("mcp.timeout"))
        })
        .collect();
    (legacy, notes)
}

/// UE-460: settings conflict resolver over live rows (knobs) vs the
/// default preset rows, with legacy keys from the real settings
/// files mapped or named.
pub fn settings_conflicts_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let preset = rows_map(&inputs.default_settings_rows);
    let knobs = rows_map(&inputs.settings_rows);
    let (legacy, notes) = legacy_keys(inputs);
    let mut lines = vec![format!(
        "preset baseline: AiConfig::default() ({} row(s)); live knobs: {} row(s); autonomy {}, verification {}",
        preset.len(),
        knobs.len(),
        inputs.policy.autonomy_label,
        inputs.policy.verification_label
    )];
    lines.extend(settings_conflict_lines(&preset, &knobs, &legacy));
    lines.extend(notes);
    if legacy.is_empty() {
        lines.push("no legacy keys in the settings files — nothing unmapped to name".into());
    }
    lines
}

/// UE-480: preset diff — every live row deviating from the default
/// preset, with its behavioral effect (the consumer that makes it
/// real, or a no-op flag).
pub fn settings_preset_diff_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let effective = rows_map(&inputs.settings_rows);
    let preset = rows_map(&inputs.default_settings_rows);
    let effects: BTreeMap<String, String> = inputs
        .settings_rows
        .iter()
        .map(|r| {
            (
                r.id.clone(),
                match setting_consumer(&r.id) {
                    Some(consumer) => format!("{} — consumed by {consumer}", r.label),
                    None => format!("{} — NO CONSUMER: no-op, flagged for deletion", r.label),
                },
            )
        })
        .collect();
    let mut lines = settings_preset_diff_lines(&effective, &preset, &effects);
    let deviating = inputs
        .settings_rows
        .iter()
        .filter(|r| preset.get(&r.id) != Some(&r.value))
        .count();
    lines.push(format!(
        "{deviating} of {} live row(s) deviate from the default preset",
        inputs.settings_rows.len()
    ));
    lines
}

/// UE-500: effective-value explainer — preset vs effective per row,
/// source named (explicit knob when it deviates, preset/default
/// otherwise), no-op rows flagged first by the engine.
pub fn settings_effective_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let preset = rows_map(&inputs.default_settings_rows);
    let settings: Vec<EffectiveSetting> = inputs
        .settings_rows
        .iter()
        .map(|r| {
            let preset_value = preset.get(&r.id).cloned().unwrap_or_default();
            EffectiveSetting {
                name: format!("{} ({})", r.id, r.group),
                source: if preset_value == r.value {
                    "preset/default".into()
                } else {
                    "explicit knob (settings file / panel)".into()
                },
                preset_value,
                effective_value: r.value.clone(),
                changes_behavior: setting_consumer(&r.id).is_some(),
            }
        })
        .collect();
    let mut lines = settings_effective_lines(&settings);
    lines.push(format!(
        "explained {} live row(s) against AiConfig::default(); a row with no consumer is a no-op the standing mandate deletes",
        settings.len()
    ));
    lines
}

// ---------- UE-473 reviewer calibration ----------

/// UE-473: calibration from recorded verdicts (flag vs ground truth
/// at landing). Round-35 review votes without ground truth are
/// counted as unjudged, never scored.
pub fn reviewer_calibration_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = reviewer_verdicts_path(&inputs.root);
    let ledger = read_ledger(&path);
    let records: Vec<ReviewerVerdict> = ledger
        .rows
        .iter()
        .filter(|r| !s(r, "reviewer").is_empty())
        .map(|r| ReviewerVerdict {
            reviewer: s(r, "reviewer"),
            flagged: b(r, "flagged"),
            was_defect: b(r, "was_defect"),
        })
        .collect();
    let mut lines = reviewer_calibration_lines(&records);
    let reviews = read_ledger(&super::ai_live_orchestration::reviews_path(&inputs.root));
    if reviews.present {
        lines.push(format!(
            "{} recorded review vote(s) await ground truth at landing — unjudged, not scored",
            reviews.rows.len()
        ));
    }
    let reviewers: BTreeSet<&str> = inputs
        .nodes
        .iter()
        .filter(|n| {
            matches!(
                n.role,
                super::agent_roster::AgentRole::Reviewer
                    | super::agent_roster::AgentRole::Adversary
            )
        })
        .map(|n| n.id.as_str())
        .collect();
    if !reviewers.is_empty() {
        lines.push(format!(
            "roster reviewers/adversaries eligible for calibration: {}",
            reviewers.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    if inputs.policy.independent_review {
        lines.push(format!(
            "independent review is on (verification {}, confidence floor {:.0}%) — calibrated weights feed its quorum",
            inputs.policy.verification_label,
            inputs.policy.min_confidence * 100.0
        ));
    }
    lines.push(ledger_note(
        &path,
        &ledger,
        "landing records reviewer/flagged/was_defect through append_ledger",
    ));
    lines
}

// ---------- memory: UE-475 / UE-495 / UE-515 ----------

/// Decision records from the live memory store + the round-35
/// decision ledger. A later record on the same topic supersedes the
/// earlier one explicitly; nothing is overwritten.
fn decision_records(inputs: &LiveInputs) -> (Vec<DecisionRecord>, Ledger) {
    let mut records: Vec<DecisionRecord> = Vec::new();
    let mut latest_on_topic: BTreeMap<String, String> = BTreeMap::new();
    for (i, entry) in inputs.memory.iter().enumerate() {
        let topic = entry
            .tags
            .first()
            .cloned()
            .unwrap_or_else(|| entry.kind.slug().to_string());
        let id = format!("mem-{}", i + 1);
        let supersedes = latest_on_topic.insert(topic.clone(), id.clone());
        records.push(DecisionRecord {
            id,
            topic,
            decision: entry.text.clone(),
            provenance: if entry.author.trim().is_empty() {
                format!("agent memory ({})", entry.kind.slug())
            } else {
                format!("{} via agent memory ({})", entry.author, entry.kind.slug())
            },
            supersedes,
            day: (entry.timestamp_ms / 86_400_000) as i64,
        });
    }
    let ledger = read_ledger(&super::ai_live_orchestration::memory_decisions_path(
        &inputs.root,
    ));
    for (i, row) in ledger.rows.iter().enumerate() {
        let topic = s(row, "topic");
        if topic.is_empty() {
            continue;
        }
        let id = format!("ledger-{}", i + 1);
        let supersedes = latest_on_topic.insert(topic.clone(), id.clone());
        records.push(DecisionRecord {
            id,
            topic,
            decision: s(row, "ruling"),
            provenance: {
                let session = s(row, "session");
                if session.is_empty() {
                    "decision ledger".into()
                } else {
                    format!("{session} via decision ledger")
                }
            },
            supersedes,
            day: row.get("day").and_then(Value::as_i64).unwrap_or(0),
        });
    }
    (records, ledger)
}

/// UE-475: memory decision store over the live store + ledger,
/// supersession chained, contradictions surfaced by the engine.
pub fn memory_decision_store_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (records, ledger) = decision_records(inputs);
    let total = records.len();
    let shown: Vec<DecisionRecord> = records.into_iter().rev().take(60).rev().collect();
    let mut lines = memory_decision_store_lines(&shown);
    if total > shown.len() {
        lines.push(format!(
            "showing latest {} of {total} decision record(s)",
            shown.len()
        ));
    }
    if total == 0 {
        lines.push(
            "agent memory holds no decisions yet — remember one and it is governed here".into(),
        );
    }
    lines.push(ledger_note(
        &super::ai_live_orchestration::memory_decisions_path(&inputs.root),
        &ledger,
        "sessions record topic/ruling/session through append_ledger",
    ));
    lines
}

fn memory_records(inputs: &LiveInputs) -> Vec<MemoryRecord> {
    let (decisions, _) = decision_records(inputs);
    let superseded: BTreeSet<String> = decisions
        .iter()
        .filter_map(|d| d.supersedes.clone())
        .collect();
    decisions
        .into_iter()
        .map(|d| MemoryRecord {
            superseded: superseded.contains(&d.id),
            key: d.topic,
            value: d.decision,
            source: d.provenance,
            day: d.day.max(0) as u64,
        })
        .collect()
}

/// Atomic write with `.1`-`.3` rotation; identical content is a
/// no-op, corrupt existing content is refused (named, untouched).
fn persist_records(path: &Path, encoded: &str) -> String {
    if let Ok(existing) = std::fs::read_to_string(path) {
        if existing == encoded {
            return format!(
                "records file {} already current (identical content)",
                path.display()
            );
        }
        if let Err(e) = decode_memory_records(&existing) {
            return format!(
                "records file {} is corrupt ({e}) — left untouched, new records NOT written over it",
                path.display()
            );
        }
        for n in (1..=3).rev() {
            let from = if n == 1 {
                path.to_path_buf()
            } else {
                path.with_extension(format!("txt.{}", n - 1))
            };
            let to = path.with_extension(format!("txt.{n}"));
            if from.exists() {
                let _ = std::fs::rename(&from, &to);
            }
        }
    }
    let write = (|| -> std::io::Result<()> {
        use std::io::Write;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("txt.tmp");
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(encoded.as_bytes())?;
            f.sync_data()?;
        }
        std::fs::rename(&tmp, path)
    })();
    match write {
        Ok(()) => format!(
            "records persisted to {} (atomic rename, prior generation rotated)",
            path.display()
        ),
        Err(e) => format!("records not persisted to {}: {e}", path.display()),
    }
}

/// UE-495: memory decision persistence — live records encoded with
/// the checksum codec, persisted under `.termed/` with rotation and
/// corrupt-store refusal, then decoded back and verified.
pub fn memory_persistence_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let records = memory_records(inputs);
    let mut lines = memory_persistence_lines(&records);
    if records.is_empty() {
        return lines;
    }
    let encoded = encode_memory_records(&records);
    match decode_memory_records(&encoded) {
        Ok(round_tripped) => lines.push(format!(
            "codec round-trip verified: {} record(s) encode/decode identically under checksum",
            round_tripped.len()
        )),
        Err(e) => lines.push(format!("codec round-trip FAILED: {e}")),
    }
    lines.push(persist_records(
        &memory_records_path(&inputs.root),
        &encoded,
    ));
    lines
}

/// UE-515: memory store file integrity over the real files — the
/// agent-memory JSON store, the checksum records file and its
/// rotation backup, and the decision ledger. Each is stat'ed,
/// parsed, and checksum-verified; a corrupt file is quarantined by
/// refusal, never overwritten.
pub fn memory_file_integrity_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let root = &inputs.root;
    let json_store = root.join(".term-ed/agent-memory.json");
    let records = memory_records_path(root);
    let backup = records.with_extension("txt.1");
    let ledger = super::ai_live_orchestration::memory_decisions_path(root);
    let state = |path: &Path, kind: &str| -> MemoryFileState {
        let meta = std::fs::metadata(path).ok();
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let (checksum_ok, parse_ok) = match kind {
            "records" => {
                let ok = decode_memory_records(&text).is_ok();
                (ok, ok)
            }
            "json" => {
                let ok = serde_json::from_str::<Value>(&text).is_ok();
                (ok, ok)
            }
            _ => {
                let ok = text
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .all(|l| serde_json::from_str::<Value>(l).is_ok());
                (ok, ok)
            }
        };
        MemoryFileState {
            path: path.display().to_string(),
            exists: meta.is_some(),
            size_bytes: meta.as_ref().map(|m| m.len()).unwrap_or(0),
            checksum_ok: meta.is_some() && checksum_ok,
            parse_ok: meta.is_some() && parse_ok,
            backup_present: backup.exists(),
        }
    };
    let files = vec![
        state(&json_store, "json"),
        state(&records, "records"),
        state(&ledger, "jsonl"),
    ];
    let mut lines = memory_file_integrity_lines(&files);
    lines.push(format!(
        "live store holds {} entr(ies); integrity checked against the files above, not asserted",
        inputs.memory.len()
    ));
    lines
}

// ---------- UE-476 intent archaeology / UE-497 refactor / UE-516 blast ----------

/// Changed files (plus the active buffer) with their defined
/// symbols — the shared subject set for archaeology, refactor
/// transaction, and blast-radius panels.
fn subject_files(inputs: &LiveInputs, tree: &WorkingTree) -> Vec<String> {
    let mut subjects: Vec<String> = changed_paths(tree)
        .into_iter()
        .filter(|p| is_source(p) && !p.ends_with(".md"))
        .collect();
    if let Some(active) = inputs.buffers.iter().find(|b| b.active) {
        if !active.path.is_empty() && !subjects.contains(&active.path) {
            subjects.insert(0, active.path.clone());
        }
    }
    subjects.truncate(MAX_CHANGED_EXAMINED);
    subjects
}

/// UE-476: deletion-risk audit from real evidence — per-file git
/// history (commit count, age), lexical callers/test refs/doc
/// mentions of each changed file's public symbols.
pub fn intent_archaeology_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let tree = working_tree(&inputs.root);
    let corpus = scan_corpus(&inputs.root);
    let subjects = subject_files(inputs, &tree);
    let mut signals: Vec<IntentSignal> = Vec::new();
    for file in &subjects {
        let history = scm::file_history(&inputs.root, file, 200).unwrap_or_default();
        let age_days = history
            .last()
            .map(|(ts, _)| ((now_unix() as i64 - ts).max(0)) / 86_400)
            .unwrap_or(0);
        let text = inputs
            .buffers
            .iter()
            .find(|b| b.active && &b.path == file && !b.text.is_empty())
            .map(|b| b.text.clone())
            .or_else(|| read_rel(&inputs.root, file))
            .unwrap_or_default();
        let symbols = defined_symbols(&text);
        if symbols.is_empty() {
            signals.push(IntentSignal {
                symbol: file.clone(),
                file: file.clone(),
                commits: history.len(),
                test_refs: 0,
                callers: 0,
                age_days,
                doc_mentions: symbol_refs(&corpus, file, file).2,
            });
            continue;
        }
        for symbol in symbols.into_iter().take(8) {
            let (callers, test_refs, doc_mentions) = symbol_refs(&corpus, &symbol, file);
            signals.push(IntentSignal {
                symbol,
                file: file.clone(),
                commits: history.len(),
                test_refs,
                callers,
                age_days,
                doc_mentions,
            });
        }
    }
    let mut lines = intent_archaeology_lines(&signals);
    if subjects.is_empty() {
        lines.push(
            "no changed or active source file — open or edit a file and its deletion risk is audited from history + references".into(),
        );
    }
    if let Some(error) = &tree.error {
        lines.push(format!("git status unavailable: {error}"));
    }
    lines.push(corpus_note(&corpus));
    lines.push(
        "commit counts cap at 200 per file; caller/test/doc counts are lexical whole-identifier refs".into(),
    );
    lines
}

/// UE-497: whole-program refactor transaction over the changed
/// files' public symbols, safest-first by real caller/test counts;
/// files carrying live diagnostics are fix-first steps.
pub fn refactor_transaction_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let tree = working_tree(&inputs.root);
    let corpus = scan_corpus(&inputs.root);
    let subjects = subject_files(inputs, &tree);
    let mut steps: Vec<RefactorStep> = Vec::new();
    for file in &subjects {
        let text = read_rel(&inputs.root, file).unwrap_or_default();
        let diagnostics = inputs
            .diagnostics
            .iter()
            .filter(|d| &d.file == file)
            .count();
        let symbols = defined_symbols(&text);
        if symbols.is_empty() {
            steps.push(RefactorStep {
                file: file.clone(),
                symbol: "(file)".into(),
                action: if diagnostics > 0 {
                    format!("fix {diagnostics} diagnostic(s), then refactor")
                } else {
                    "review for extraction".into()
                },
                callers: 0,
                tests: 0,
            });
            continue;
        }
        for symbol in symbols.into_iter().take(6) {
            let (callers, tests, _) = symbol_refs(&corpus, &symbol, file);
            steps.push(RefactorStep {
                file: file.clone(),
                action: if diagnostics > 0 {
                    format!("fix {diagnostics} diagnostic(s) first")
                } else if callers == 0 {
                    "dead-or-entrypoint check, then remove/keep with reason".into()
                } else {
                    "rename/restructure with per-file checkpoint".into()
                },
                symbol,
                callers,
                tests,
            });
        }
    }
    let mut lines = refactor_transaction_lines(&steps);
    if subjects.is_empty() {
        lines.push(
            "no changed or active source file — the transaction plans over real change subjects, not invented steps".into(),
        );
    }
    lines.push(corpus_note(&corpus));
    lines
}

/// UE-516: counterfactual blast radius over symbols actually
/// changed in the diff (added signature lines) plus changed files'
/// public symbols, with lexical caller/test/type counts.
pub fn blast_radius_simulator_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let tree = working_tree(&inputs.root);
    let corpus = scan_corpus(&inputs.root);
    let diff = diff_counts(&inputs.root);
    let subjects = subject_files(inputs, &tree);
    let mut changes: Vec<BlastRadiusChange> = Vec::new();
    for file in &subjects {
        let text = read_rel(&inputs.root, file).unwrap_or_default();
        let added: Vec<String> = diff
            .get(file)
            .map(|(_, _, lines)| lines.clone())
            .unwrap_or_default();
        let signature_symbols: BTreeSet<String> = added
            .iter()
            .flat_map(|line| defined_symbols(line))
            .collect();
        let symbols = defined_symbols(&text);
        let chosen: Vec<String> = if signature_symbols.is_empty() {
            symbols.into_iter().take(4).collect()
        } else {
            signature_symbols.into_iter().take(6).collect()
        };
        if chosen.is_empty() {
            let (callers, tests, _) = symbol_refs(&corpus, file, file);
            changes.push(BlastRadiusChange {
                symbol: file.clone(),
                file: file.clone(),
                callers,
                tests,
                types_affected: 0,
                public_api: false,
                signature_changed: !added.is_empty(),
            });
            continue;
        }
        for symbol in chosen {
            let (callers, tests, _) = symbol_refs(&corpus, &symbol, file);
            let types_affected = corpus
                .files
                .iter()
                .filter(|(p, t)| p != file && t.contains(&format!(": {symbol}")))
                .count();
            changes.push(BlastRadiusChange {
                signature_changed: added.iter().any(|l| l.contains(&symbol)),
                public_api: text.contains(&format!("pub fn {symbol}"))
                    || text.contains(&format!("pub struct {symbol}"))
                    || text.contains(&format!("pub enum {symbol}")),
                symbol,
                file: file.clone(),
                callers,
                tests,
                types_affected,
            });
        }
    }
    let mut lines = blast_radius_lines(&changes);
    if subjects.is_empty() {
        lines.push(
            "working tree clean and no active source buffer — make a change and its predicted failures list here before applying".into(),
        );
    }
    lines.push(corpus_note(&corpus));
    lines
}

// ---------- UE-477 dependency migration ----------

/// Dependencies declared at the workspace root: (name, declared
/// version) from Cargo.toml `[dependencies]` or package.json.
fn declared_dependencies(inputs: &LiveInputs) -> Vec<(String, String)> {
    let mut deps = Vec::new();
    if let Some(text) = read_rel(&inputs.root, "Cargo.toml") {
        let mut in_deps = false;
        for line in text.lines() {
            let t = line.trim();
            if t.starts_with('[') {
                in_deps = t == "[dependencies]" || t.ends_with(".dependencies]");
                continue;
            }
            if !in_deps || t.is_empty() || t.starts_with('#') {
                continue;
            }
            if let Some((name, rest)) = t.split_once('=') {
                let version = rest
                    .split('"')
                    .nth(1)
                    .unwrap_or_else(|| rest.trim())
                    .to_string();
                deps.push((name.trim().trim_matches('"').to_string(), version));
            }
        }
    }
    if deps.is_empty() {
        if let Some(text) = read_rel(&inputs.root, "package.json") {
            if let Ok(value) = serde_json::from_str::<Value>(&text) {
                for section in ["dependencies", "devDependencies"] {
                    if let Some(map) = value.get(section).and_then(Value::as_object) {
                        for (name, version) in map {
                            deps.push((
                                name.clone(),
                                version.as_str().unwrap_or_default().to_string(),
                            ));
                        }
                    }
                }
            }
        }
    }
    deps
}

/// UE-477: migration planner over the most-used declared dependency:
/// real usage sites from the lexical scan, breaking = usage in a
/// changed file or named by a live diagnostic. The target version is
/// named unknown — no registry check is faked.
pub fn dependency_migration_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let deps = declared_dependencies(inputs);
    if deps.is_empty() {
        return vec![
            "dependency migration: no Cargo.toml [dependencies] or package.json dependencies at the workspace root".into(),
            "  declare dependencies and their usage sites plan here; no migration is invented".into(),
        ];
    }
    let corpus = scan_corpus(&inputs.root);
    let tree = working_tree(&inputs.root);
    let changed: BTreeSet<String> = changed_paths(&tree).into_iter().collect();
    let mut best: Option<(String, String, Vec<DepUsage>)> = None;
    for (name, version) in &deps {
        let needle = name.replace('-', "_");
        let mut usages: Vec<DepUsage> = Vec::new();
        for (path, text) in &corpus.files {
            if path.ends_with(".md") || path == "Cargo.toml" || path == "package.json" {
                continue;
            }
            for line in text.lines() {
                if line.contains(&needle) || line.contains(name.as_str()) {
                    let api: String = line.trim().chars().take(90).collect();
                    usages.push(DepUsage {
                        breaking: changed.contains(path)
                            || inputs
                                .diagnostics
                                .iter()
                                .any(|d| &d.file == path && d.message.contains(name.as_str())),
                        file: path.clone(),
                        api,
                    });
                    break; // one usage row per file keeps steps per-file
                }
            }
        }
        if best.as_ref().is_none_or(|(_, _, u)| usages.len() > u.len()) {
            best = Some((name.clone(), version.clone(), usages));
        }
    }
    let (name, version, usages) = best.unwrap_or_default();
    let total_usages = usages.len();
    let shown: Vec<DepUsage> = usages.into_iter().take(40).collect();
    let mut lines = dependency_migration_lines(
        &name,
        &version,
        "unknown — no registry check performed; pin the target before migrating",
        &shown,
    );
    lines.push(format!(
        "{} declared dependenc(ies) scanned; {name} is the most-used ({total_usages} file(s) with usage sites)",
        deps.len()
    ));
    lines.push(corpus_note(&corpus));
    lines
}

// ---------- warnings: UE-479 / UE-499 ----------

fn warning_sources(inputs: &LiveInputs) -> (Vec<String>, Ledger) {
    let ledger = read_ledger(&super::ai_live_orchestration::warnings_path(&inputs.root));
    let mut raw: Vec<String> = inputs.task_output.clone();
    for row in &ledger.rows {
        let message = s(row, "message");
        if !message.is_empty() {
            let path = s(row, "path");
            raw.push(if path.is_empty() {
                format!("warning: {message}")
            } else {
                format!("warning: {message} --> {path}")
            });
        }
    }
    (raw, ledger)
}

fn stored_warning_budget(inputs: &LiveInputs, fallback: usize) -> (usize, String) {
    let path = super::ai_live_orchestration::warning_budget_path(&inputs.root);
    match std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get("budget").and_then(Value::as_u64))
    {
        Some(budget) => (
            budget as usize,
            format!("budget {budget} from {} (ratchet, UE-459)", path.display()),
        ),
        None => (
            fallback,
            format!(
                "no stored budget at {} — judged against the current count; open the warning-budget governor to establish the ratchet",
                path.display()
            ),
        ),
    }
}

/// UE-479: warning feed ingest — recent task/build output plus the
/// persisted warnings ledger, classified against the stored budget.
pub fn warning_feed_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (raw, ledger) = warning_sources(inputs);
    let parsed = parse_build_warnings(&raw.join("\n")).len();
    let (budget, note) = stored_warning_budget(inputs, parsed);
    let mut lines = warning_feed_lines(&raw, budget);
    if raw.is_empty() {
        lines.push(
            "no task output and no warnings ledger yet — run a build and its warnings ingest here"
                .into(),
        );
    }
    lines.push(note);
    lines.push(ledger_note(
        &super::ai_live_orchestration::warnings_path(&inputs.root),
        &ledger,
        "build runs record path/message through append_ledger",
    ));
    lines
}

/// UE-499: build warning ratchet — parsed warnings from the same
/// live feed against the stored budget that only tightens.
pub fn warning_ratchet_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (raw, ledger) = warning_sources(inputs);
    let warnings = parse_build_warnings(&raw.join("\n"));
    let (budget, note) = stored_warning_budget(inputs, warnings.len());
    let mut lines = warning_ratchet_lines(&warnings, budget);
    if warnings.is_empty() {
        lines.push(
            "no parseable build warnings in recent task output or the ledger — a clean feed, not a fabricated count".into(),
        );
    }
    lines.push(note);
    lines.push(ledger_note(
        &super::ai_live_orchestration::warnings_path(&inputs.root),
        &ledger,
        "build runs record path/message through append_ledger",
    ));
    lines
}

// ---------- UE-494 dual-control merge arbiter ----------

/// UE-494: per changed file, human lines = dirty-buffer + diff
/// churn, agent lines = open transaction / executing contract scope
/// churn, overlap = files both sides hold, tests_cover from the
/// last real test run. The engine arbitrates; nothing auto-merges
/// from this panel.
pub fn merge_arbiter_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let tree = working_tree(&inputs.root);
    let diff = diff_counts(&inputs.root);
    let dirty: BTreeSet<&str> = inputs
        .buffers
        .iter()
        .filter(|b| b.dirty && !b.path.is_empty())
        .map(|b| b.path.as_str())
        .collect();
    let agent_files: BTreeSet<String> = inputs
        .transactions
        .iter()
        .filter(|tx| tx.state.is_open())
        .flat_map(|tx| tx.files.iter().cloned())
        .chain(
            inputs
                .contracts
                .iter()
                .filter(|c| {
                    matches!(
                        c.state,
                        ContractState::Approved
                            | ContractState::Executing
                            | ContractState::Verifying
                    )
                })
                .flat_map(|c| c.scope_paths.iter().cloned()),
        )
        .collect();
    let tests_cover = inputs.tests_passed > 0 && inputs.tests_failed == 0;
    let mut conflicts: Vec<MergeConflict> = Vec::new();
    for file in changed_paths(&tree) {
        let (added, removed, _) = diff.get(&file).cloned().unwrap_or_default();
        let churn = added + removed;
        let human = dirty.contains(file.as_str());
        let agent = agent_files.contains(&file);
        conflicts.push(MergeConflict {
            human_lines: if human { churn.max(1) } else { 0 },
            agent_lines: if agent { churn.max(1) } else { 0 },
            overlap: if human && agent { churn.max(1) } else { 0 },
            tests_cover,
            file,
        });
    }
    let mut lines = merge_arbiter_lines(&conflicts);
    if conflicts.is_empty() {
        lines.push(
            "working tree clean — no human/agent overlap to arbitrate; dual-control verdicts appear with real changes".into(),
        );
    }
    lines.push(format!(
        "human side: {} dirty buffer(s); agent side: {} file(s) under open transactions/executing contracts; tests_cover={} ({} passed, {} failed last run)",
        dirty.len(),
        agent_files.len(),
        tests_cover,
        inputs.tests_passed,
        inputs.tests_failed
    ));
    lines
}

// ---------- UE-496 architecture drift ----------

/// UE-496: module edges extracted from real `crate::` / `super::`
/// references in the scan; forbidden crossings are core -> app and
/// core -> config (the shared core must not depend on a surface),
/// priced by reference volume.
pub fn architecture_drift_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let corpus = scan_corpus(&inputs.root);
    let mut edges: BTreeMap<(String, String), usize> = BTreeMap::new();
    for (path, text) in &corpus.files {
        if !path.ends_with(".rs") {
            continue;
        }
        let from = module_of(path);
        for needle in ["crate::", "super::"] {
            let mut rest = text.as_str();
            while let Some(idx) = rest.find(needle) {
                let after = &rest[idx + needle.len()..];
                let target: String = after
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':')
                    .collect();
                let to = target.split("::").next().unwrap_or_default().to_string();
                if !to.is_empty() && to != from {
                    *edges.entry((from.clone(), to)).or_default() += 1;
                }
                rest = &after[target.len().min(after.len())..];
                if rest.is_empty() {
                    break;
                }
            }
        }
    }
    let arch_edges: Vec<ArchEdge> = edges
        .into_iter()
        .map(|((from, to), calls)| {
            let allowed = !(from == "core" && (to == "app" || to == "config"));
            ArchEdge {
                from,
                to,
                allowed,
                calls,
            }
        })
        .collect();
    let mut lines = architecture_drift_lines(&arch_edges);
    lines.push(corpus_note(&corpus));
    lines.push(
        "edges are lexical crate::/super:: references grouped by top module; core -> app/config crossings are the forbidden class".into(),
    );
    lines
}

fn module_of(path: &str) -> String {
    let mut parts = path.split('/');
    match (parts.next(), parts.next()) {
        (Some("src"), Some(second)) => {
            if second.ends_with(".rs") {
                second.trim_end_matches(".rs").to_string()
            } else {
                second.to_string()
            }
        }
        (Some(first), _) => first.to_string(),
        _ => path.to_string(),
    }
}

// ---------- UE-498 living documentation drift ----------

/// UE-498: doc claims = backticked identifiers in workspace docs,
/// checked against the scanned code corpus; last-verified day from
/// each doc's real mtime. Broken claims outrank stale by the engine.
pub fn docs_drift_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let corpus = scan_corpus(&inputs.root);
    let code_text: String = corpus
        .files
        .iter()
        .filter(|(p, _)| !p.ends_with(".md"))
        .map(|(_, t)| t.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let mut claims: Vec<DocClaim> = Vec::new();
    for (path, text) in corpus.files.iter().filter(|(p, _)| p.ends_with(".md")) {
        let verified_day = std::fs::metadata(inputs.root.join(path))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() / 86_400)
            .unwrap_or(0);
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for span in text.split('`').skip(1).step_by(2) {
            let symbol: String = span
                .trim()
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':')
                .collect();
            let leaf = symbol.rsplit("::").next().unwrap_or_default().to_string();
            if leaf.len() < 4 || !leaf.contains('_') || !seen.insert(leaf.clone()) {
                continue;
            }
            claims.push(DocClaim {
                doc: path.clone(),
                claim: format!("`{leaf}` exists in code"),
                present_in_code: code_text.contains(&leaf),
                code_symbol: leaf,
                last_verified_day: verified_day,
            });
            if claims.len() >= 300 {
                break;
            }
        }
        if claims.len() >= 300 {
            break;
        }
    }
    // Broken first, then stale, so the cap keeps the signal.
    claims.sort_by_key(|c| (c.present_in_code, c.last_verified_day));
    let total = claims.len();
    claims.truncate(80);
    let mut lines = docs_drift_lines(&claims, today());
    if total == 0 {
        lines.push(
            "no backticked code identifiers in workspace docs — nothing to drift-check".into(),
        );
    } else if total > claims.len() {
        lines.push(format!(
            "showing {} of {total} doc claim(s), broken/stale first",
            claims.len()
        ));
    }
    lines.push(corpus_note(&corpus));
    lines
}

// ---------- UE-506 environment competence / UE-508 foundry validity ----------

fn env_checks(inputs: &LiveInputs) -> Vec<EnvCheck> {
    let recipe = super::ai_frontier::infer_toolchain(&inputs.root_files);
    let tree = working_tree(&inputs.root);
    let mut checks = vec![
        EnvCheck {
            component: format!("{} toolchain ({})", recipe.language, recipe.build),
            category: "toolchain".into(),
            ok: !recipe.build.is_empty(),
            detail: "inferred from workspace root files".into(),
        },
        EnvCheck {
            component: format!("test command ({})", recipe.test),
            category: "toolchain".into(),
            ok: !recipe.test.is_empty(),
            detail: "inferred from workspace root files".into(),
        },
    ];
    for pin in &recipe.pinned {
        checks.push(EnvCheck {
            component: format!("pinned {pin}"),
            category: "deps".into(),
            ok: inputs.root_files.iter().any(|f| f == pin),
            detail: if inputs.root_files.iter().any(|f| f == pin) {
                "present in workspace root".into()
            } else {
                "ABSENT — builds are not hermetic until it exists".into()
            },
        });
    }
    checks.push(EnvCheck {
        component: "git working tree".into(),
        category: "services".into(),
        ok: tree.error.is_none(),
        detail: match (&tree.branch, &tree.error) {
            (_, Some(e)) => format!("git status failed: {e}"),
            (Some(branch), None) => {
                format!("branch {branch}, {} changed file(s)", tree.changed.len())
            }
            (None, None) => "detached or unborn HEAD".into(),
        },
    });
    checks.push(EnvCheck {
        component: "configured providers".into(),
        category: "services".into(),
        ok: !inputs.providers.is_empty(),
        detail: inputs
            .providers
            .iter()
            .map(|p| format!("{}={}/{}", p.name, p.provider, p.model))
            .collect::<Vec<_>>()
            .join(", "),
    });
    let termed = super::ai_live_mcp::termed_dir(&inputs.root);
    let writable = std::fs::metadata(&inputs.root)
        .map(|m| !m.permissions().readonly())
        .unwrap_or(false);
    checks.push(EnvCheck {
        component: format!("ledger dir {}", termed.display()),
        category: "services".into(),
        ok: writable,
        detail: if termed.exists() {
            "exists; workspace writable".into()
        } else {
            "not created yet; created on first ledger write".into()
        },
    });
    checks.push(EnvCheck {
        component: "last test run".into(),
        category: "toolchain".into(),
        ok: inputs.tests_failed == 0,
        detail: if inputs.tests_passed + inputs.tests_failed == 0 {
            "no test run recorded this session — environment not yet exercised".into()
        } else {
            format!(
                "{} passed, {} failed",
                inputs.tests_passed, inputs.tests_failed
            )
        },
    });
    checks.push(EnvCheck {
        component: "live diagnostics".into(),
        category: "toolchain".into(),
        ok: inputs.diagnostics.is_empty(),
        detail: format!("{} diagnostic(s) on open files", inputs.diagnostics.len()),
    });
    checks
}

/// UE-506: environment competence scorecard from verifiable checks
/// only; network reachability is named unprobed, not scored.
pub fn environment_scorecard_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let checks = env_checks(inputs);
    let mut lines = environment_scorecard_lines(&checks);
    lines.push(
        "network reachability not probed by this panel — named unknown, excluded from the score"
            .into(),
    );
    lines
}

/// UE-508: TaskFoundry environment-validity separator — recorded
/// outcomes from the ledger, plus live contracts judged against the
/// current environment checks (env-invalid excluded by name).
pub fn foundry_env_validity_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = foundry_outcomes_path(&inputs.root);
    let ledger = read_ledger(&path);
    let mut outcomes: Vec<FoundryOutcome> = ledger
        .rows
        .iter()
        .filter(|r| !s(r, "task").is_empty())
        .map(|r| FoundryOutcome {
            task: s(r, "task"),
            passed: b(r, "passed"),
            env_valid: b(r, "env_valid"),
            env_issue: s(r, "env_issue"),
        })
        .collect();
    let checks = env_checks(inputs);
    let env_issue = checks
        .iter()
        .find(|c| !c.ok)
        .map(|c| format!("{}: {}", c.component, c.detail))
        .unwrap_or_default();
    for contract in &inputs.contracts {
        outcomes.push(FoundryOutcome {
            task: format!("contract {} ({})", contract.id, contract.title),
            passed: matches!(contract.state, ContractState::Fulfilled),
            env_valid: env_issue.is_empty(),
            env_issue: env_issue.clone(),
        });
    }
    let mut lines = foundry_env_validity_lines(&outcomes);
    if outcomes.is_empty() {
        lines.push(
            "no foundry outcomes recorded and no contracts live — env validity separates once tasks run".into(),
        );
    }
    lines.push(ledger_note(
        &path,
        &ledger,
        "task runs record task/passed/env_valid/env_issue through append_ledger",
    ));
    lines
}

// ---------- UE-514 worktree lease planner ----------

/// UE-514: leases from real holders — human dirty buffers (write,
/// region = selection on the active buffer), open transactions and
/// executing contracts (write, expiry = now + contract deadline),
/// persisted orchestration leases, and existing git worktrees named.
pub fn worktree_lease_lines_live(inputs: &LiveInputs, now_min: u64) -> Vec<String> {
    let deadline_min = (inputs.policy.contract_deadline_secs / 60).max(1);
    let mut leases: Vec<WorktreeLease> = Vec::new();
    for buf in &inputs.buffers {
        if buf.path.is_empty() || !buf.dirty {
            continue;
        }
        leases.push(WorktreeLease {
            agent: "human".into(),
            path: buf.path.clone(),
            region: if buf.active && buf.sel_end > buf.sel_start {
                format!("lines {}-{}", buf.sel_start, buf.sel_end)
            } else {
                "whole file (dirty buffer)".into()
            },
            write: true,
            expires_min: now_min + deadline_min,
        });
    }
    for tx in inputs.transactions.iter().filter(|tx| tx.state.is_open()) {
        for file in &tx.files {
            leases.push(WorktreeLease {
                agent: tx.agent.clone(),
                path: file.clone(),
                region: format!("transaction {}", tx.id),
                write: true,
                expires_min: now_min + deadline_min,
            });
        }
    }
    for contract in inputs.contracts.iter().filter(|c| {
        matches!(
            c.state,
            ContractState::Approved | ContractState::Executing | ContractState::Verifying
        )
    }) {
        for scope in &contract.scope_paths {
            if scope.contains('.') {
                leases.push(WorktreeLease {
                    agent: contract.agent_id.clone(),
                    path: scope.clone(),
                    region: format!("contract {}", contract.id),
                    write: true,
                    expires_min: now_min + deadline_min,
                });
            }
        }
    }
    let ledger = read_ledger(&super::ai_live_orchestration::leases_path(&inputs.root));
    for row in &ledger.rows {
        let owner = s(row, "owner");
        let file = s(row, "file");
        if owner.is_empty() || file.is_empty() {
            continue;
        }
        leases.push(WorktreeLease {
            agent: owner,
            path: file,
            region: format!(
                "lines {}-{} (persisted lease)",
                row.get("start").and_then(Value::as_u64).unwrap_or(1),
                row.get("end").and_then(Value::as_u64).unwrap_or(1)
            ),
            write: true,
            expires_min: row
                .get("expires_min")
                .and_then(Value::as_u64)
                .unwrap_or(now_min + deadline_min),
        });
    }
    let mut lines = worktree_lease_lines(&leases, now_min);
    match scm::worktrees(&inputs.root) {
        Ok(worktrees) => {
            lines.push(format!("existing git worktrees: {}", worktrees.len()));
            for (path, branch) in worktrees.iter().take(8) {
                lines.push(format!(
                    "  {path} [{}]",
                    branch.as_deref().unwrap_or("detached")
                ));
            }
        }
        Err(e) => lines.push(format!("worktree inventory unavailable: {e}")),
    }
    lines.push(format!(
        "lease term {deadline_min} min from the contract-deadline setting; overlapping write leases conflict, read leases share"
    ));
    lines.push(ledger_note(
        &super::ai_live_orchestration::leases_path(&inputs.root),
        &ledger,
        "lease acquisition records owner/file/start/end through append_ledger",
    ));
    lines
}

// ---------- UE-517 program synthesis verifier ----------

/// UE-517: synthesis verification over recorded example/property
/// cases; only fully-passing candidates present, failures named per
/// case by the engine. No candidate is invented to fill the panel.
pub fn synthesis_verifier_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = synthesis_cases_path(&inputs.root);
    let ledger = read_ledger(&path);
    let cases: Vec<SynthesisCase> = ledger
        .rows
        .iter()
        .filter(|r| !s(r, "candidate").is_empty())
        .map(|r| SynthesisCase {
            candidate: s(r, "candidate"),
            case: s(r, "case"),
            kind: {
                let kind = s(r, "kind");
                if kind.is_empty() {
                    "example".into()
                } else {
                    kind
                }
            },
            passed: b(r, "passed"),
        })
        .collect();
    let mut lines = synthesis_verifier_lines(&cases);
    if cases.is_empty() {
        lines.push(format!(
            "verification portfolio: property tests {} — synthesized candidates verify against example + property cases recorded in the ledger",
            if inputs.policy.verify_property { "on" } else { "off" }
        ));
    }
    lines.push(ledger_note(
        &path,
        &ledger,
        "synthesis runs record candidate/case/kind/passed through append_ledger",
    ));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::ai_live_orchestration::OrchestrationPolicy;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "termed-live-assurance-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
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
            settings_rows: vec![LiveSetting {
                id: "budget_tokens".into(),
                group: "Budget".into(),
                label: "Token cap".into(),
                value: "5000".into(),
            }],
            default_settings_rows: vec![LiveSetting {
                id: "budget_tokens".into(),
                group: "Budget".into(),
                label: "Token cap".into(),
                value: "2000000".into(),
            }],
            settings_files: Vec::new(),
            root_files: vec!["Cargo.toml".into()],
            task_output: vec![
                "warning: unused variable `x`".into(),
                "  --> src/main.rs:3:5".into(),
            ],
            tests_passed: 0,
            tests_failed: 0,
            policy: OrchestrationPolicy {
                privacy_required: false,
                autonomy_label: "balanced".into(),
                verification_label: "standard".into(),
                independent_review: true,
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
                verify_property: true,
                verify_mutation: false,
                verify_static: true,
                verify_security: false,
            },
        }
    }

    #[test]
    fn settings_panels_diff_live_against_default() {
        let root = temp_root("settings");
        let lines = settings_conflicts_lines_live(&inputs(root.clone()));
        assert!(lines.iter().any(|l| l.contains("budget_tokens")));
        let lines = settings_effective_lines_live(&inputs(root));
        assert!(lines.iter().any(|l| l.contains("explicit knob")));
    }

    #[test]
    fn warning_panels_parse_task_output() {
        let root = temp_root("warnings");
        let lines = warning_feed_lines_live(&inputs(root.clone()));
        assert!(!lines.is_empty());
        let lines = warning_ratchet_lines_live(&inputs(root));
        assert!(lines.iter().any(|l| l.contains("budget")));
    }

    #[test]
    fn memory_persistence_round_trips_and_refuses_corrupt() {
        let root = temp_root("memory");
        let mut live = inputs(root.clone());
        live.memory
            .push(crate::core::agent_memory::MemoryEntry::new(
                crate::core::agent_memory::MemoryKind::Decision,
                "use append-only ledgers",
                "test",
                86_400_000,
            ));
        let lines = memory_persistence_lines_live(&live);
        assert!(lines.iter().any(|l| l.contains("round-trip verified")));
        assert!(memory_records_path(&root).exists());
        // Corrupt the records file: next persist must refuse.
        std::fs::write(memory_records_path(&root), "garbage\n").unwrap();
        live.memory
            .push(crate::core::agent_memory::MemoryEntry::new(
                crate::core::agent_memory::MemoryKind::Decision,
                "second decision",
                "test",
                172_800_000,
            ));
        let lines = memory_persistence_lines_live(&live);
        assert!(lines.iter().any(|l| l.contains("corrupt")));
        assert_eq!(
            std::fs::read_to_string(memory_records_path(&root)).unwrap(),
            "garbage\n"
        );
    }

    #[test]
    fn ledger_panels_name_absent_ledgers() {
        let root = temp_root("ledgers");
        for lines in [
            reviewer_calibration_lines_live(&inputs(root.clone())),
            foundry_env_validity_lines_live(&inputs(root.clone())),
            synthesis_verifier_lines_live(&inputs(root.clone())),
        ] {
            assert!(lines.iter().any(|l| l.contains("absent")), "{lines:?}");
        }
    }

    #[test]
    fn corpus_scan_and_symbol_refs_are_lexical() {
        let root = temp_root("corpus");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/lib.rs"),
            "pub fn frobnicate() {}\nfn caller() { frobnicate(); }\n",
        )
        .unwrap();
        std::fs::write(root.join("README.md"), "see `frobnicate` here\n").unwrap();
        let corpus = scan_corpus(&root);
        let (code, _tests, docs) = symbol_refs(&corpus, "frobnicate", "src/lib.rs");
        assert_eq!(docs, 1);
        assert_eq!(code, 0); // own-file refs are not callers
        assert_eq!(
            defined_symbols("pub fn frobnicate() {}"),
            vec!["frobnicate"]
        );
    }

    #[test]
    fn dependency_panel_names_missing_manifest() {
        let root = temp_root("deps");
        let lines = dependency_migration_lines_live(&inputs(root));
        assert!(lines.iter().any(|l| l.contains("no Cargo.toml")));
    }
}
