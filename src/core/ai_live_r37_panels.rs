//! Round 37 packet E: live-input adapters for UE-402 (environment
//! competence), UE-422 (trace recorder), UE-466 (toolchain
//! fingerprint), UE-481 (acceptance record capture) and UE-486
//! (clean reproduction script).
//!
//! The old handlers fed these engines assumed facts: toolchain pins
//! listed whether or not the files exist, a trace recorder rebuilt
//! from formatted lines with zero tokens/latency, a fingerprint over
//! `version = build command` with `pinned = "pinned"`, acceptance
//! records invented per changed file (`author = "working-tree"`,
//! `merged_at_day = 0`, `now_day = 0`), and a one-step repro script
//! whose hermeticity was `!pinned.is_empty()`. This module feeds the
//! same engines from real state instead:
//!
//! - toolchain inference from actual root files, pin/lock files
//!   checked for presence and hashed, manifest versions parsed
//!   (Cargo.toml / package.json / pyproject.toml / global.json),
//!   and tool versions probed live (`rustc --version` etc.);
//! - the real agent trace (typed kinds, agent/tool, tokens, latency,
//!   dropped count), persisted replay-ready to a JSONL ledger with
//!   secret redaction at capture (the engine's `record`);
//! - a pinned toolchain baseline established on first open under
//!   `.termed/` so later opens measure real drift per component;
//! - acceptance records from the persisted capture ledger, applied
//!   edit transactions (captured into the ledger on open, deduped),
//!   and real git merge commits — reviewer/isolation stay unknown
//!   where nothing recorded them, never invented;
//! - a clean-reproduction plan whose steps carry the actual HEAD
//!   revision, probed toolchain version and lockfile state, written
//!   to `.termed/panels-clean-reproduction.txt` (atomic, rotated).
//!
//! Policy actually changes outcomes: `trajectory_enabled` gates trace
//! persistence, `independent_review` / `min_confidence` judge
//! acceptance capture, `verify_regression` includes/omits the test
//! step, strict verification adds a lockfile-drift step, and
//! `min_confidence` is the hermeticity bar for the environment
//! verdict. Absent ledgers are honest empty states; malformed lines
//! are counted; corrupt baselines are quarantined, never overwritten.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::ai_assurance::{toolchain_fingerprint_lines, ToolchainEntry};
use super::ai_frontier::{classify_failure, infer_toolchain, FailureClass, ToolchainRecipe};
use super::ai_governance::{
    acceptance_record_lines, clean_reproduction_lines, AcceptanceRecord, ReproStep,
};
use super::ai_live_harness as harness;
use super::ai_live_orchestration::LiveInputs;
use super::ai_orchestration::TraceRecorder;
use super::edit_transactions::TxState;

// ---------- persisted stores (.termed/) ----------

pub fn environment_ledger_path(root: &Path) -> PathBuf {
    harness::store_path(root, "panels-environment.jsonl")
}
pub fn trace_ledger_path(root: &Path) -> PathBuf {
    harness::store_path(root, "panels-trace-recorder.jsonl")
}
pub fn toolchain_baseline_path(root: &Path) -> PathBuf {
    harness::store_path(root, "panels-toolchain-baseline.json")
}
pub fn acceptance_ledger_path(root: &Path) -> PathBuf {
    harness::store_path(root, "panels-acceptance-records.jsonl")
}
pub fn reproduction_script_path(root: &Path) -> PathBuf {
    harness::store_path(root, "panels-clean-reproduction.txt")
}

// ---------- small live probes ----------

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|e| format!("git spawn: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// First line of `<cmd> --version`, or None when the tool is not on
/// PATH / fails — reported as unknown, never guessed.
fn probe_version(cmd: &str) -> Option<String> {
    let out = std::process::Command::new(cmd)
        .arg("--version")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next()?.trim().to_string();
    (!line.is_empty()).then_some(line)
}

fn root_file_text(root: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(root.join(name)).ok()
}

fn has_root(inputs: &LiveInputs, name: &str) -> bool {
    inputs.root_files.iter().any(|f| f == name)
}

const LOCKFILES: &[&str] = &[
    "Cargo.lock",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "poetry.lock",
    "uv.lock",
    "packages.lock.json",
];

fn present_lockfiles(inputs: &LiveInputs) -> Vec<String> {
    LOCKFILES
        .iter()
        .filter(|n| has_root(inputs, n))
        .map(|n| n.to_string())
        .collect()
}

/// `key = "value"` inside `[section]` of a TOML-ish manifest. Pure.
pub fn toml_string_value(text: &str, section: &str, key: &str) -> Option<String> {
    let mut current = "";
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            current = line[1..line.len() - 1].trim();
            continue;
        }
        if current != section {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == key {
                let v = v.trim().trim_matches('"').trim_matches('\'');
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// Nested string field of a JSON manifest, e.g. `["sdk","version"]`.
pub fn json_string_value(text: &str, path: &[&str]) -> Option<String> {
    let mut cur: Value = serde_json::from_str(text).ok()?;
    for key in path {
        cur = cur.get(*key)?.clone();
    }
    cur.as_str().map(str::to_string)
}

/// Canonical fingerprint the assurance engine computes (same FNV-1a
/// over sorted `component=version`), so the stored baseline and the
/// engine agree. Pure.
pub fn canonical_fingerprint(entries: &[ToolchainEntry]) -> String {
    let mut sorted: Vec<&ToolchainEntry> = entries.iter().collect();
    sorted.sort_by(|a, b| a.component.cmp(&b.component));
    let canonical: Vec<String> = sorted
        .iter()
        .map(|e| format!("{}={}", e.component, e.version))
        .collect();
    harness::fnv1a_hex(&canonical.join(";"))
}

/// Real toolchain facts: probed tool versions, parsed manifest
/// versions, pin/lock files present-or-absent with content hashes.
/// `pinned` is left None here; the baseline fills it (UE-466).
pub fn toolchain_entries(inputs: &LiveInputs, recipe: &ToolchainRecipe) -> Vec<ToolchainEntry> {
    let locks = present_lockfiles(inputs);
    let any_lock = !locks.is_empty();
    let mut entries: Vec<ToolchainEntry> = Vec::new();
    let mut push = |component: String, version: String, lockfile: bool| {
        if !entries.iter().any(|e| e.component == component) {
            entries.push(ToolchainEntry {
                component,
                version,
                pinned: None,
                lockfile,
            });
        }
    };
    let tools: &[&str] = match recipe.language.as_str() {
        "rust" => &["rustc", "cargo"],
        "node" => &["node", "npm"],
        "python" => &["python3"],
        "dotnet" => &["dotnet"],
        _ => &[],
    };
    for tool in tools {
        push(
            (*tool).to_string(),
            probe_version(tool).unwrap_or_else(|| "not found on PATH (version unknown)".into()),
            any_lock,
        );
    }
    if let Some(toml) = root_file_text(&inputs.root, "Cargo.toml") {
        if let Some(v) = toml_string_value(&toml, "package", "version") {
            push("Cargo.toml package version".into(), v, any_lock);
        }
        if let Some(v) = toml_string_value(&toml, "package", "edition") {
            push("Cargo.toml edition".into(), v, any_lock);
        }
        if let Some(v) = toml_string_value(&toml, "package", "rust-version") {
            push("Cargo.toml rust-version (MSRV)".into(), v, any_lock);
        }
    }
    if let Some(text) = root_file_text(&inputs.root, "rust-toolchain.toml") {
        if let Some(v) = toml_string_value(&text, "toolchain", "channel") {
            push("rust-toolchain.toml channel".into(), v, any_lock);
        }
    }
    if let Some(pkg) = root_file_text(&inputs.root, "package.json") {
        if let Some(v) = json_string_value(&pkg, &["version"]) {
            push("package.json version".into(), v, any_lock);
        }
        if let Some(v) = json_string_value(&pkg, &["engines", "node"]) {
            push("package.json engines.node".into(), v, any_lock);
        }
    }
    if let Some(py) = root_file_text(&inputs.root, "pyproject.toml") {
        if let Some(v) = toml_string_value(&py, "project", "version") {
            push("pyproject.toml version".into(), v, any_lock);
        }
        if let Some(v) = toml_string_value(&py, "project", "requires-python") {
            push("pyproject.toml requires-python".into(), v, any_lock);
        }
    }
    if let Some(g) = root_file_text(&inputs.root, "global.json") {
        if let Some(v) = json_string_value(&g, &["sdk", "version"]) {
            push("global.json sdk.version".into(), v, any_lock);
        }
    }
    // Pin files the recipe expects: present (hashed) or honestly absent.
    for pin in &recipe.pinned {
        let version = match root_file_text(&inputs.root, pin) {
            Some(text) => format!("fnv1a:{}", harness::fnv1a_hex(&text)),
            None => "absent".into(),
        };
        push(pin.clone(), version, LOCKFILES.contains(&pin.as_str()));
    }
    for lock in &locks {
        if let Some(text) = root_file_text(&inputs.root, lock) {
            push(
                lock.clone(),
                format!("fnv1a:{}", harness::fnv1a_hex(&text)),
                true,
            );
        }
    }
    entries
}

// ---------- UE-402 environment competence ----------

/// Failure-class tallies over real task/build output lines. Pure.
pub fn failure_class_counts(lines: &[String]) -> BTreeMap<&'static str, usize> {
    let mut counts = BTreeMap::new();
    for line in lines {
        let key = match classify_failure(line) {
            FailureClass::Product => "product",
            FailureClass::Dependency => "dependency",
            FailureClass::Environment => "environment",
            FailureClass::Unknown => "unknown",
        };
        *counts.entry(key).or_insert(0) += 1;
    }
    counts
}

pub fn environment_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let recipe = infer_toolchain(&inputs.root_files);
    let entries = toolchain_entries(inputs, &recipe);
    let fingerprint = canonical_fingerprint(&entries);
    let head = git(&inputs.root, &["rev-parse", "--short", "HEAD"]);
    let dirty = git(&inputs.root, &["status", "--porcelain"])
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count());
    let mut lines = vec![harness::panel_header(
        "environment competence (live)",
        &[
            ("root files", inputs.root_files.len()),
            ("toolchain facts", entries.len()),
            ("diagnostics", inputs.diagnostics.len()),
            ("task-output lines", inputs.task_output.len()),
        ],
    )];
    lines.extend(recipe.lines());
    // Pins verified against the actual root, not assumed.
    for pin in &recipe.pinned {
        lines.push(format!(
            "pin {pin}: {}",
            if has_root(inputs, pin) {
                "present"
            } else {
                "ABSENT — recipe is not hermetic until it exists"
            }
        ));
    }
    for e in &entries {
        lines.push(format!("  {} = {}", e.component, e.version));
    }
    lines.push(format!("environment fingerprint: {fingerprint}"));
    match &head {
        Ok(rev) => lines.push(format!(
            "revision: HEAD {rev}, {} changed path(s) in working tree",
            dirty
                .as_ref()
                .map(|n| n.to_string())
                .unwrap_or_else(|_| "unknown".into())
        )),
        Err(e) => lines.push(format!("revision: unknown ({e})")),
    }
    lines.push(format!(
        "last test run: {} passed, {} failed{}",
        inputs.tests_passed,
        inputs.tests_failed,
        if inputs.tests_passed == 0 && inputs.tests_failed == 0 {
            " (no test run recorded this session)"
        } else {
            ""
        }
    ));
    // Failure separation over the real task output, with examples.
    if inputs.task_output.is_empty() {
        lines.push(
            "failure classification: no task/build output captured yet — run a task or build"
                .into(),
        );
    } else {
        let counts = failure_class_counts(&inputs.task_output);
        let summary: Vec<String> = ["product", "dependency", "environment", "unknown"]
            .iter()
            .map(|k| format!("{k} {}", counts.get(k).copied().unwrap_or(0)))
            .collect();
        lines.push(format!(
            "failure classes over {} task-output line(s): {}",
            inputs.task_output.len(),
            summary.join(" · ")
        ));
        for class in [
            FailureClass::Environment,
            FailureClass::Dependency,
            FailureClass::Product,
        ] {
            if let Some(example) = inputs
                .task_output
                .iter()
                .find(|l| classify_failure(l) == class)
            {
                lines.push(format!("  e.g. {class:?}: {}", truncate(example, 120)));
            }
        }
        lines.push("environment/dependency failures never count against the agent (RP-09)".into());
    }
    // Hermeticity bar from policy: min_confidence is the threshold.
    let pins_present = recipe.pinned.iter().filter(|p| has_root(inputs, p)).count();
    let hermetic_pct = if recipe.pinned.is_empty() {
        0.0
    } else {
        pins_present as f64 * 100.0 / recipe.pinned.len() as f64
    };
    let bar = inputs.policy.min_confidence * 100.0;
    lines.push(format!(
        "hermetic pins {pins_present}/{} ({hermetic_pct:.0}%) vs policy bar {bar:.0}% \
         (min_confidence): {}",
        recipe.pinned.len(),
        if hermetic_pct >= bar {
            "meets bar"
        } else {
            "BELOW BAR — environment failures are suspect first"
        }
    ));
    if inputs.policy.privacy_required {
        lines.push("privacy_required: network reachability not probed (local-only policy)".into());
    } else {
        lines.push("network reachability not probed by this panel — named unknown".into());
    }
    // Recorder: append a snapshot only when fingerprint/revision moved.
    let path = environment_ledger_path(&inputs.root);
    let ledger = harness::read_jsonl(&path);
    if let Some(w) = harness::malformed_line(&ledger, &path) {
        lines.push(w);
    }
    let rev = head.clone().unwrap_or_default();
    let last = ledger.values.last();
    let moved = last.is_none_or(|v| {
        v.get("fingerprint").and_then(Value::as_str) != Some(fingerprint.as_str())
            || v.get("head").and_then(Value::as_str) != Some(rev.as_str())
    });
    if moved {
        let record = json!({
            "unix": harness::now_unix(),
            "fingerprint": fingerprint,
            "head": rev,
            "language": recipe.language,
            "pins_present": pins_present,
            "pins_expected": recipe.pinned.len(),
        });
        match harness::append_jsonl(&path, &record) {
            Ok(()) => lines.push(format!(
                "environment snapshot recorded to {} ({} prior)",
                path.display(),
                ledger.values.len()
            )),
            Err(e) => lines.push(format!("environment snapshot NOT recorded: {e}")),
        }
    } else {
        lines.push(format!(
            "environment unchanged since last snapshot ({} in {})",
            ledger.values.len(),
            path.display()
        ));
    }
    lines
}

fn truncate(text: &str, cap: usize) -> String {
    let mut out: String = text.chars().take(cap).collect();
    if text.chars().count() > cap {
        out.push('…');
    }
    out
}

// ---------- UE-422 trace recorder ----------

pub fn trace_recorder_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let mut rec = TraceRecorder::default();
    for ev in &inputs.trace {
        let summary = match &ev.tool {
            Some(tool) => format!("{} [{}] {}", ev.agent_id, tool, ev.summary),
            None => format!("{} {}", ev.agent_id, ev.summary),
        };
        // record() redacts secrets at capture and re-sequences.
        rec.record(ev.kind.label(), &summary, ev.tokens, ev.latency_ms);
    }
    let mut lines = vec![harness::panel_header(
        "trace recorder (live)",
        &[
            ("events retained", inputs.trace.len()),
            ("dropped (ring full)", inputs.trace_dropped as usize),
        ],
    )];
    lines.extend(rec.lines());
    // Per-kind tallies from the typed events themselves.
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    let mut cost_cents: u64 = 0;
    for ev in &inputs.trace {
        *kinds.entry(ev.kind.label()).or_insert(0) += 1;
        cost_cents = cost_cents.saturating_add(ev.cost_cents);
    }
    if !kinds.is_empty() {
        let parts: Vec<String> = kinds.iter().map(|(k, n)| format!("{k} {n}")).collect();
        lines.push(format!("by kind: {}", parts.join(" · ")));
        lines.push(format!(
            "recorded cost: {} cents across retained events",
            cost_cents
        ));
    }
    if inputs.trace_dropped > 0 {
        lines.push(format!(
            "⚠ {} event(s) dropped from the ring buffer before capture — replay is partial",
            inputs.trace_dropped
        ));
    }
    // Persist replay-ready, deduped by (seq, unix_ms); policy gates it.
    let path = trace_ledger_path(&inputs.root);
    let ledger = harness::read_jsonl(&path);
    if let Some(w) = harness::malformed_line(&ledger, &path) {
        lines.push(w);
    }
    if !inputs.policy.trajectory_enabled {
        lines.push(format!(
            "trajectory recording disabled by policy — {} persisted event(s) in {} left as-is, \
             nothing appended",
            ledger.values.len(),
            path.display()
        ));
        return lines;
    }
    let seen: BTreeSet<(u64, u64)> = ledger
        .values
        .iter()
        .filter_map(|v| Some((v.get("seq")?.as_u64()?, v.get("unix_ms")?.as_u64()?)))
        .collect();
    let mut appended = 0usize;
    let mut append_error: Option<String> = None;
    for (ev, recorded) in inputs.trace.iter().zip(rec.events.iter()) {
        if seen.contains(&(ev.seq, ev.unix_ms)) {
            continue;
        }
        let record = json!({
            "seq": ev.seq,
            "unix_ms": ev.unix_ms,
            "agent": ev.agent_id,
            "kind": ev.kind.label(),
            "tool": ev.tool,
            "summary": recorded.summary,
            "tokens": ev.tokens,
            "cost_cents": ev.cost_cents,
            "latency_ms": ev.latency_ms,
        });
        match harness::append_jsonl(&path, &record) {
            Ok(()) => appended += 1,
            Err(e) => {
                append_error = Some(e);
                break;
            }
        }
    }
    match append_error {
        Some(e) => lines.push(format!(
            "trace persistence stopped after {appended} append(s): {e}"
        )),
        None => lines.push(format!(
            "replay ledger {}: {} persisted event(s), {appended} appended this open \
             (secrets redacted at capture)",
            path.display(),
            ledger.values.len() + appended
        )),
    }
    lines
}

// ---------- UE-466 toolchain fingerprint ----------

struct Baseline {
    fingerprint: String,
    components: BTreeMap<String, String>,
    recorded_unix: u64,
}

fn read_baseline(path: &Path) -> Result<Option<Baseline>, String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(None);
    };
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("baseline parse: {e}"))?;
    let fingerprint = value
        .get("fingerprint")
        .and_then(Value::as_str)
        .ok_or("baseline missing fingerprint")?
        .to_string();
    let mut components = BTreeMap::new();
    if let Some(obj) = value.get("components").and_then(Value::as_object) {
        for (k, v) in obj {
            if let Some(v) = v.as_str() {
                components.insert(k.clone(), v.to_string());
            }
        }
    }
    Ok(Some(Baseline {
        fingerprint,
        components,
        recorded_unix: value
            .get("recorded_unix")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    }))
}

pub fn toolchain_fingerprint_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let recipe = infer_toolchain(&inputs.root_files);
    let mut entries = toolchain_entries(inputs, &recipe);
    let path = toolchain_baseline_path(&inputs.root);
    let mut notes: Vec<String> = Vec::new();
    let baseline = match read_baseline(&path) {
        Ok(Some(b)) => Some(b),
        Ok(None) => {
            // First open establishes the pinned baseline (recorder
            // precedent); drift is measured from here on.
            let fingerprint = canonical_fingerprint(&entries);
            let components: BTreeMap<String, String> = entries
                .iter()
                .map(|e| (e.component.clone(), e.version.clone()))
                .collect();
            let doc = json!({
                "fingerprint": fingerprint,
                "components": components,
                "recorded_unix": harness::now_unix(),
            });
            match harness::atomic_write_rotated(&path, &format!("{doc}\n"), 2) {
                Ok(_) => {
                    notes.push(format!(
                        "no pinned baseline existed — established {} at fingerprint {fingerprint}; \
                         future opens measure drift against it",
                        path.display()
                    ));
                    read_baseline(&path).ok().flatten()
                }
                Err(e) => {
                    notes.push(format!("baseline NOT established: {e}"));
                    None
                }
            }
        }
        Err(e) => {
            // Corrupt baseline: quarantine as evidence, then re-pin.
            match harness::quarantine(&path) {
                Ok(q) => notes.push(format!(
                    "corrupt baseline ({e}) quarantined to {}; re-open to establish a fresh pin",
                    q.display()
                )),
                Err(qe) => notes.push(format!(
                    "corrupt baseline ({e}) left untouched; quarantine failed: {qe}"
                )),
            }
            None
        }
    };
    let pinned_fingerprint = baseline.as_ref().and_then(|b| {
        for entry in &mut entries {
            entry.pinned = b.components.get(&entry.component).cloned();
        }
        u64::from_str_radix(&b.fingerprint, 16).ok()
    });
    let mut lines = vec![harness::panel_header(
        "toolchain fingerprint (live)",
        &[("components", entries.len())],
    )];
    lines.extend(toolchain_fingerprint_lines(&entries, pinned_fingerprint));
    if let Some(b) = &baseline {
        let drifted: Vec<String> = entries
            .iter()
            .filter(|e| {
                b.components
                    .get(&e.component)
                    .is_some_and(|p| p != &e.version)
            })
            .map(|e| e.component.clone())
            .collect();
        let new_components: Vec<String> = entries
            .iter()
            .filter(|e| !b.components.contains_key(&e.component))
            .map(|e| e.component.clone())
            .collect();
        lines.push(format!(
            "baseline pinned at unix {} ({} component(s)); drifted: {}; new since pin: {}",
            b.recorded_unix,
            b.components.len(),
            if drifted.is_empty() {
                "none".into()
            } else {
                drifted.join(", ")
            },
            if new_components.is_empty() {
                "none".into()
            } else {
                new_components.join(", ")
            }
        ));
        if inputs.policy.verification_label == "strict" && !drifted.is_empty() {
            lines.push(
                "strict verification: toolchain drift must be re-verified before scoring \
                 agent outcomes"
                    .into(),
            );
        }
    }
    lines.extend(notes);
    lines
}

// ---------- UE-481 acceptance record capture ----------

/// One acceptance record from a ledger JSON object. Pure; missing
/// fields stay empty/zero so the engine flags them, never invented.
pub fn acceptance_from_json(value: &Value) -> AcceptanceRecord {
    let s = |k: &str| {
        value
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    AcceptanceRecord {
        patch: s("patch"),
        author: s("author"),
        reviewer: s("reviewer"),
        isolated: value
            .get("isolated")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        evidence_independent: value
            .get("evidence_independent")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize,
        evidence_self: value
            .get("evidence_self")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize,
        tests_passed: value
            .get("tests_passed")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        merged_at_day: value
            .get("merged_at_day")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    }
}

pub fn acceptance_record_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let now_day = harness::now_unix() / 86_400;
    let path = acceptance_ledger_path(&inputs.root);
    let ledger = harness::read_jsonl(&path);
    let mut notes: Vec<String> = Vec::new();
    if let Some(w) = harness::malformed_line(&ledger, &path) {
        notes.push(w);
    }
    let mut records: Vec<AcceptanceRecord> =
        ledger.values.iter().map(acceptance_from_json).collect();
    let captured: BTreeSet<String> = records.iter().map(|r| r.patch.clone()).collect();
    // Capture applied transactions into the ledger on open (deduped):
    // author/evidence/day are real; reviewer and isolation were not
    // recorded by the transaction, so they stay unknown and the
    // engine flags the capture defect honestly.
    let mut appended = 0usize;
    for tx in inputs
        .transactions
        .iter()
        .filter(|tx| tx.state == TxState::Applied)
    {
        if captured.contains(&tx.id) {
            continue;
        }
        let day = tx.decided_ms.unwrap_or(tx.created_ms) / 86_400_000;
        let record = AcceptanceRecord {
            patch: tx.id.clone(),
            author: tx.agent.clone(),
            reviewer: String::new(),
            isolated: false,
            evidence_independent: tx.verification.len(),
            evidence_self: 0,
            tests_passed: inputs.tests_failed == 0 && inputs.tests_passed > 0,
            merged_at_day: day,
        };
        let doc = json!({
            "patch": record.patch,
            "author": record.author,
            "reviewer": record.reviewer,
            "isolated": record.isolated,
            "evidence_independent": record.evidence_independent,
            "evidence_self": record.evidence_self,
            "tests_passed": record.tests_passed,
            "merged_at_day": record.merged_at_day,
            "source": "applied edit transaction captured on panel open",
        });
        match harness::append_jsonl(&path, &doc) {
            Ok(()) => {
                appended += 1;
                records.push(record);
            }
            Err(e) => {
                notes.push(format!("acceptance capture append failed: {e}"));
                records.push(record);
            }
        }
    }
    // Real merge commits: author and day from git; reviewer unknown.
    let mut merges = 0usize;
    match git(
        &inputs.root,
        &["log", "--merges", "-n", "10", "--format=%H%x09%an%x09%at"],
    ) {
        Ok(text) => {
            for line in text.lines() {
                let mut parts = line.split('\t');
                let (Some(hash), Some(author), Some(at)) =
                    (parts.next(), parts.next(), parts.next())
                else {
                    continue;
                };
                let patch = format!("merge {}", &hash[..hash.len().min(12)]);
                if records.iter().any(|r| r.patch == patch) {
                    continue;
                }
                merges += 1;
                records.push(AcceptanceRecord {
                    patch,
                    author: author.to_string(),
                    reviewer: String::new(),
                    isolated: false,
                    evidence_independent: 0,
                    evidence_self: 0,
                    tests_passed: false,
                    merged_at_day: at.parse::<u64>().unwrap_or(0) / 86_400,
                });
            }
        }
        Err(e) => notes.push(format!("merge history unknown: {e}")),
    }
    let mut lines = vec![harness::panel_header(
        "acceptance record capture (live)",
        &[
            ("ledger records", ledger.values.len()),
            ("captured this open", appended),
            ("merge commits", merges),
        ],
    )];
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "acceptance records",
            &path,
            "applied edit transactions captured on open, merge commits, or records \
             appended at merge time (patch/author/reviewer/isolated/evidence/tests/day)",
        ));
    } else {
        lines.extend(acceptance_record_lines(&records, now_day));
    }
    lines.push(
        "reviewer/isolation are unknown where nothing recorded them — flagged as capture \
         defects, not filled in"
            .into(),
    );
    if !inputs.policy.independent_review {
        lines.push(
            "policy: independent_review is off — missing-reviewer defects are policy-allowed \
             here, but still not PatchProof-grade"
                .into(),
        );
    }
    let clean = records
        .iter()
        .filter(|r| {
            !r.patch.is_empty()
                && !r.author.is_empty()
                && !r.reviewer.is_empty()
                && r.reviewer != r.author
                && r.isolated
                && r.evidence_independent > 0
                && r.tests_passed
                && r.merged_at_day <= now_day
                && now_day - r.merged_at_day <= 90
        })
        .count();
    if !records.is_empty() {
        let frac = clean as f64 / records.len() as f64;
        lines.push(format!(
            "clean captures {clean}/{} ({:.0}%) vs policy min_confidence {:.0}%: {}",
            records.len(),
            frac * 100.0,
            inputs.policy.min_confidence * 100.0,
            if frac >= inputs.policy.min_confidence {
                "meets bar"
            } else {
                "BELOW BAR"
            }
        ));
    }
    lines.extend(notes);
    lines
}

// ---------- UE-486 clean reproduction script ----------

/// Ordered repro steps from real state. Pure given its inputs:
/// HEAD revision, probed tool version, lockfile presence and policy
/// decide the steps and their expectations.
pub fn repro_steps(
    recipe: &ToolchainRecipe,
    head: Option<&str>,
    tool_version: Option<&str>,
    lockfiles: &[String],
    pins_present: usize,
    verify_regression: bool,
    strict: bool,
) -> Vec<ReproStep> {
    let hermetic = !lockfiles.is_empty() && pins_present == recipe.pinned.len();
    let mut steps = vec![ReproStep {
        command: "git rev-parse HEAD".into(),
        expected: match head {
            Some(rev) => format!("prints {rev} (the reported revision)"),
            None => "prints the reported revision (unknown here — git HEAD unreadable)".into(),
        },
        hermetic: true,
    }];
    if strict && !lockfiles.is_empty() {
        steps.push(ReproStep {
            command: format!("git diff --exit-code -- {}", lockfiles.join(" ")),
            expected: "exit 0 — lockfiles match the reported revision exactly".into(),
            hermetic: true,
        });
    }
    if !recipe.build.is_empty() {
        steps.push(ReproStep {
            command: recipe.build.clone(),
            expected: match tool_version {
                Some(v) => format!("exit 0 under {v}"),
                None => "exit 0 (toolchain version unknown — record it first)".into(),
            },
            hermetic,
        });
    }
    if verify_regression && !recipe.test.is_empty() {
        steps.push(ReproStep {
            command: recipe.test.clone(),
            expected: "exit 0 — full suite green on the clean checkout".into(),
            hermetic,
        });
    }
    steps
}

pub fn clean_reproduction_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let recipe = infer_toolchain(&inputs.root_files);
    let lockfiles = present_lockfiles(inputs);
    let pins_present = recipe.pinned.iter().filter(|p| has_root(inputs, p)).count();
    let head = git(&inputs.root, &["rev-parse", "HEAD"]).ok();
    let tool = match recipe.language.as_str() {
        "rust" => Some("rustc"),
        "node" => Some("node"),
        "python" => Some("python3"),
        "dotnet" => Some("dotnet"),
        _ => None,
    };
    let tool_version = tool.and_then(probe_version);
    let steps = repro_steps(
        &recipe,
        head.as_deref(),
        tool_version.as_deref(),
        &lockfiles,
        pins_present,
        inputs.policy.verify_regression,
        inputs.policy.verification_label == "strict",
    );
    let workspace = inputs.root.to_string_lossy().into_owned();
    let mut lines = vec![harness::panel_header(
        "clean reproduction script (live)",
        &[
            ("steps", steps.len()),
            ("lockfiles", lockfiles.len()),
            ("pins present", pins_present),
        ],
    )];
    lines.extend(clean_reproduction_lines(&workspace, &steps));
    if recipe.build.is_empty() {
        lines.push(
            "toolchain unknown from root files — build/test steps cannot be named honestly".into(),
        );
    }
    if !inputs.policy.verify_regression {
        lines.push(
            "policy: verify_regression is off — test step omitted; turn it on to include it".into(),
        );
    }
    let counts = failure_class_counts(&inputs.task_output);
    let env_failures = counts.get("environment").copied().unwrap_or(0)
        + counts.get("dependency").copied().unwrap_or(0);
    if env_failures > 0 {
        lines.push(format!(
            "{env_failures} environment/dependency failure line(s) in current task output — \
             reproduce the environment first, product second"
        ));
    }
    // Persist the script (atomic + rotated; identical = no-op).
    let mut script = String::new();
    script.push_str("# clean reproduction — generated by term-ed (UE-486)\n");
    script.push_str(&format!("# workspace: {workspace}\n"));
    script.push_str(&format!(
        "# revision: {}\n",
        head.as_deref().unwrap_or("unknown")
    ));
    script.push_str(&format!(
        "# toolchain: {} ({})\n",
        recipe.language,
        tool_version.as_deref().unwrap_or("version unknown")
    ));
    for (i, step) in steps.iter().enumerate() {
        script.push_str(&format!(
            "\n# step {} hermetic={} expect: {}\n{}\n",
            i + 1,
            step.hermetic,
            step.expected,
            step.command
        ));
    }
    let path = reproduction_script_path(&inputs.root);
    match harness::atomic_write_rotated(&path, &script, 2) {
        Ok(true) => lines.push(format!("script written to {}", path.display())),
        Ok(false) => lines.push(format!(
            "script unchanged at {} (already current)",
            path.display()
        )),
        Err(e) => lines.push(format!("script NOT written: {e}")),
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_and_json_manifest_parsing() {
        let toml = "[package]\nname = \"x\"\nversion = \"1.2.3\"\nedition = \"2021\"\n\
                    [dependencies]\nversion = \"9.9.9\"\n";
        assert_eq!(
            toml_string_value(toml, "package", "version").as_deref(),
            Some("1.2.3")
        );
        assert_eq!(toml_string_value(toml, "package", "missing"), None);
        let pkg = r#"{"version":"0.1.0","engines":{"node":">=20"}}"#;
        assert_eq!(
            json_string_value(pkg, &["engines", "node"]).as_deref(),
            Some(">=20")
        );
        assert_eq!(json_string_value("not json", &["version"]), None);
    }

    #[test]
    fn fingerprint_is_order_independent_and_version_sensitive() {
        let a = vec![
            ToolchainEntry {
                component: "rustc".into(),
                version: "1.80".into(),
                pinned: None,
                lockfile: true,
            },
            ToolchainEntry {
                component: "Cargo.lock".into(),
                version: "fnv1a:abc".into(),
                pinned: None,
                lockfile: true,
            },
        ];
        let mut b = a.clone();
        b.reverse();
        assert_eq!(canonical_fingerprint(&a), canonical_fingerprint(&b));
        b[0].version = "fnv1a:def".into();
        assert_ne!(canonical_fingerprint(&a), canonical_fingerprint(&b));
    }

    #[test]
    fn failure_counts_classify_real_output() {
        let lines = vec![
            "error[E0308]: mismatched types".to_string(),
            "bash: cargo: command not found".to_string(),
            "failed to download `serde`".to_string(),
            "Compiling term-ed".to_string(),
        ];
        let counts = failure_class_counts(&lines);
        assert_eq!(counts.get("product"), Some(&1));
        assert_eq!(counts.get("environment"), Some(&1));
        assert_eq!(counts.get("dependency"), Some(&1));
        assert_eq!(counts.get("unknown"), Some(&1));
    }

    #[test]
    fn acceptance_from_json_keeps_missing_fields_empty() {
        let rec = acceptance_from_json(&json!({"patch": "tx-1", "author": "root"}));
        assert_eq!(rec.patch, "tx-1");
        assert!(rec.reviewer.is_empty());
        assert_eq!(rec.merged_at_day, 0);
        let full = acceptance_from_json(&json!({
            "patch": "p", "author": "a", "reviewer": "b", "isolated": true,
            "evidence_independent": 2, "evidence_self": 1,
            "tests_passed": true, "merged_at_day": 20000
        }));
        assert_eq!(full.reviewer, "b");
        assert_eq!(full.evidence_independent, 2);
    }

    #[test]
    fn repro_steps_follow_policy_and_lockfiles() {
        let recipe = ToolchainRecipe {
            language: "rust".into(),
            build: "cargo build --release".into(),
            test: "cargo test".into(),
            pinned: vec!["Cargo.lock".into()],
        };
        let steps = repro_steps(
            &recipe,
            Some("abc123"),
            Some("rustc 1.80"),
            &["Cargo.lock".to_string()],
            1,
            true,
            true,
        );
        assert_eq!(steps.len(), 4);
        assert!(steps.iter().all(|s| s.hermetic));
        assert!(steps[0].expected.contains("abc123"));
        // Regression off + not strict + no lockfile: build step only,
        // and it is honestly non-hermetic.
        let steps = repro_steps(&recipe, None, None, &[], 0, false, false);
        assert_eq!(steps.len(), 2);
        assert!(!steps[1].hermetic);
        assert!(steps[0].expected.contains("unknown"));
    }
}
