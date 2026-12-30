//! Ludicrous-20 packet A: intent compiler, counterfactual timelines,
//! proof-carrying edits, adversarial twin, and self-healing build.
//!
//! Standalone module: std only, no `crate::` references, no network, and
//! no destructive actions. Every entry point returns `(title, hint)` rows
//! for info-list display and does bounded work (caps on files, bytes,
//! subprocess time, and captured output). Artifacts land under
//! `<root>/.termed/ludicrous/`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

type Rows = Vec<(String, String)>;

const MAX_ROWS: usize = 80;
const MAX_COPY_FILES: usize = 2_000;
const MAX_COPY_BYTES: u64 = 64 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const GIT_TIMEOUT: Duration = Duration::from_secs(10);
const BUILD_TIMEOUT: Duration = Duration::from_secs(60);
const GIT_OUTPUT_CAP: usize = 1024 * 1024;
const BUILD_OUTPUT_CAP: usize = 256 * 1024;
const SKIP_DIRS: &[&str] = &[".git", ".termed", "target", "node_modules", ".hg", ".svn"];

fn row(rows: &mut Rows, title: impl Into<String>, hint: impl Into<String>) {
    if rows.len() < MAX_ROWS {
        rows.push((title.into(), hint.into()));
    }
}

fn ludicrous_dir(root: &Path) -> PathBuf {
    root.join(".termed").join("ludicrous")
}

fn ensure_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))
}

fn write_artifact(path: &Path, body: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        ensure_dir(parent)?;
    }
    fs::write(path, body).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut last_dash = true; // suppress leading dash
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 40 {
            break;
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() {
        "timeline".to_string()
    } else {
        out
    }
}

// ---------------------------------------------------------------------------
// Bounded subprocess execution (poll + kill on timeout, capped capture).
// ---------------------------------------------------------------------------

struct CmdOut {
    status: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
    truncated: bool,
}

fn drain_capped(
    mut pipe: impl Read + Send + 'static,
    cap: usize,
) -> std::thread::JoinHandle<(Vec<u8>, bool)> {
    std::thread::spawn(move || {
        let mut kept: Vec<u8> = Vec::new();
        let mut truncated = false;
        let mut buf = [0u8; 8192];
        loop {
            match pipe.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if kept.len() < cap {
                        let take = (cap - kept.len()).min(n);
                        kept.extend_from_slice(&buf[..take]);
                        if take < n {
                            truncated = true;
                        }
                    } else {
                        truncated = true; // keep draining so the child never blocks
                    }
                }
            }
        }
        (kept, truncated)
    })
}

fn run_bounded(
    program: &str,
    args: &[&str],
    cwd: &Path,
    timeout: Duration,
    cap: usize,
) -> Result<CmdOut, String> {
    let mut child = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                format!("command not found: `{program}` (not on PATH)")
            } else {
                format!("cannot spawn `{program}`: {e}")
            }
        })?;
    let out_thread = child.stdout.take().map(|p| drain_capped(p, cap));
    let err_thread = child.stderr.take().map(|p| drain_capped(p, cap));
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status.code().unwrap_or(-1)),
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("waiting on `{program}` failed: {e}")),
        }
    };
    let (stdout, t1) = out_thread.and_then(|h| h.join().ok()).unwrap_or_default();
    let (stderr, t2) = err_thread.and_then(|h| h.join().ok()).unwrap_or_default();
    Ok(CmdOut {
        status,
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        timed_out,
        truncated: t1 || t2,
    })
}

fn git(root: &Path, args: &[&str]) -> Result<CmdOut, String> {
    run_bounded("git", args, root, GIT_TIMEOUT, GIT_OUTPUT_CAP)
}

// ---------------------------------------------------------------------------
// Bounded workspace walk + content hashing (FNV-1a 64; a manifest checksum,
// not a cryptographic hash).
// ---------------------------------------------------------------------------

struct WalkResult {
    files: Vec<(String, PathBuf, u64)>, // (relative path, absolute path, size)
    truncated: bool,
}

fn walk_workspace(root: &Path, max_files: usize, max_bytes: u64) -> WalkResult {
    let mut files = Vec::new();
    let mut total: u64 = 0;
    let mut truncated = false;
    let mut stack: Vec<PathBuf> = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        // Push in reverse so traversal order is deterministic.
        for path in paths.into_iter().rev() {
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue; // never follow links out of the workspace
            }
            if meta.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !SKIP_DIRS.contains(&name) {
                    stack.push(path);
                }
            } else if meta.is_file() {
                let size = meta.len();
                if size > MAX_FILE_BYTES {
                    truncated = true;
                    continue;
                }
                if files.len() >= max_files || total.saturating_add(size) > max_bytes {
                    truncated = true;
                    continue;
                }
                let rel = path
                    .strip_prefix(root)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| path.to_string_lossy().into_owned());
                total += size;
                files.push((rel, path, size));
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    WalkResult { files, truncated }
}

fn hash_file(path: &Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    if let Ok(mut f) = fs::File::open(path) {
        let mut buf = [0u8; 8192];
        loop {
            match f.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    for &b in &buf[..n] {
                        hash ^= b as u64;
                        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
                    }
                }
            }
        }
    }
    format!("{hash:016x}")
}

/// rel-path -> (size, hash)
type Manifest = BTreeMap<String, (u64, String)>;

fn manifest_of(root: &Path) -> (Manifest, bool) {
    let walk = walk_workspace(root, MAX_COPY_FILES, MAX_COPY_BYTES);
    let mut manifest = Manifest::new();
    for (rel, abs, size) in &walk.files {
        manifest.insert(rel.clone(), (*size, hash_file(abs)));
    }
    (manifest, walk.truncated)
}

fn manifest_to_tsv(manifest: &Manifest) -> String {
    let mut out = String::from("# rel-path\tsize\tfnv1a64\n");
    for (rel, (size, hash)) in manifest {
        out.push_str(&format!("{rel}\t{size}\t{hash}\n"));
    }
    out
}

fn manifest_from_tsv(text: &str) -> Manifest {
    let mut manifest = Manifest::new();
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let mut parts = line.split('\t');
        if let (Some(rel), Some(size), Some(hash)) = (parts.next(), parts.next(), parts.next()) {
            if let Ok(size) = size.parse::<u64>() {
                manifest.insert(rel.to_string(), (size, hash.to_string()));
            }
        }
    }
    manifest
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ManifestDiff {
    added: Vec<String>,
    removed: Vec<String>,
    changed: Vec<String>,
    unchanged: usize,
}

fn diff_manifests(old: &Manifest, new: &Manifest) -> ManifestDiff {
    let mut diff = ManifestDiff::default();
    for (rel, entry) in new {
        match old.get(rel) {
            None => diff.added.push(rel.clone()),
            Some(prev) if prev != entry => diff.changed.push(rel.clone()),
            Some(_) => diff.unchanged += 1,
        }
    }
    for rel in old.keys() {
        if !new.contains_key(rel) {
            diff.removed.push(rel.clone());
        }
    }
    diff
}

fn count_test_files<'a>(paths: impl Iterator<Item = &'a str>) -> usize {
    paths
        .filter(|p| {
            let lower = p.to_ascii_lowercase();
            lower.contains("test") || lower.contains("spec") || lower.contains("__tests__")
        })
        .count()
}

// ===========================================================================
// 1. Intent compiler — goal text -> validated plan DAG (JSON + Markdown).
// ===========================================================================

#[derive(Debug, Clone)]
struct PlanStep {
    id: String,
    title: String,
    kind: String,
    deps: Vec<String>,
    checkpoint: String,
    rollback: String,
    acceptance: String,
}

fn step(
    id: &str,
    title: &str,
    kind: &str,
    deps: &[&str],
    checkpoint: &str,
    rollback: &str,
    acceptance: &str,
) -> PlanStep {
    PlanStep {
        id: id.to_string(),
        title: title.to_string(),
        kind: kind.to_string(),
        deps: deps.iter().map(|d| d.to_string()).collect(),
        checkpoint: checkpoint.to_string(),
        rollback: rollback.to_string(),
        acceptance: acceptance.to_string(),
    }
}

/// Kahn topological sort. Err names the steps stuck in a cycle (or with a
/// dependency on a step that does not exist).
fn topo_sort(steps: &[PlanStep]) -> Result<Vec<String>, String> {
    let ids: HashSet<&str> = steps.iter().map(|s| s.id.as_str()).collect();
    for s in steps {
        for dep in &s.deps {
            if !ids.contains(dep.as_str()) {
                return Err(format!("step `{}` depends on unknown step `{dep}`", s.id));
            }
        }
    }
    let mut indegree: HashMap<&str, usize> = steps
        .iter()
        .map(|s| (s.id.as_str(), s.deps.len()))
        .collect();
    let mut dependents: HashMap<&str, Vec<&str>> = HashMap::new();
    for s in steps {
        for dep in &s.deps {
            dependents
                .entry(dep.as_str())
                .or_default()
                .push(s.id.as_str());
        }
    }
    // Stable order: always take the earliest-declared ready step.
    let mut order: Vec<String> = Vec::new();
    let mut done: HashSet<&str> = HashSet::new();
    while order.len() < steps.len() {
        let next = steps
            .iter()
            .find(|s| !done.contains(s.id.as_str()) && indegree[s.id.as_str()] == 0);
        match next {
            Some(s) => {
                done.insert(s.id.as_str());
                order.push(s.id.clone());
                if let Some(list) = dependents.get(s.id.as_str()) {
                    for d in list {
                        *indegree.get_mut(d).expect("dependent is a known step") -= 1;
                    }
                }
            }
            None => {
                let stuck: Vec<&str> = steps
                    .iter()
                    .filter(|s| !done.contains(s.id.as_str()))
                    .map(|s| s.id.as_str())
                    .collect();
                return Err(format!("cycle detected among steps: {}", stuck.join(", ")));
            }
        }
    }
    Ok(order)
}

fn build_plan(goal: &str) -> Vec<PlanStep> {
    let g = goal.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| g.contains(w));
    let is_bug = has(&["bug", "fix", "crash", "broken", "regression", "error"]);
    let is_refactor = has(&[
        "refactor", "rename", "extract", "cleanup", "clean up", "migrate",
    ]);
    let is_perf = has(&[
        "perf",
        "performance",
        "slow",
        "optimize",
        "latency",
        "speed",
    ]);
    let is_ui = has(&[
        "ui", "screen", "layout", "theme", "render", "display", "widget",
    ]);
    let is_api = has(&["api", "endpoint", "route", "http", "server"]);
    let is_data = has(&[
        "database",
        "sql",
        "schema",
        "migration",
        "storage",
        "persist",
    ]);
    let is_security = has(&[
        "security",
        "auth",
        "permission",
        "token",
        "password",
        "encrypt",
    ]);
    let is_docs = has(&["doc", "readme", "guide", "comment"]);

    let mut steps = vec![step(
        "explore",
        "Explore: locate the code this goal touches and its callers/tests",
        "explore",
        &[],
        "List of files/symbols in scope written down",
        "Nothing changed yet — no rollback needed",
        "Scope list covers every file the change will touch",
    )];
    if is_bug {
        steps.push(step(
            "reproduce",
            "Reproduce: failing test or script that demonstrates the bug",
            "test",
            &["explore"],
            "Reproduction fails for the reported reason",
            "Delete the reproduction artifact",
            "Failure is deterministic, not flaky",
        ));
    }
    let design_deps: Vec<&str> = if is_bug {
        vec!["reproduce"]
    } else {
        vec!["explore"]
    };
    steps.push(step(
        "design",
        if is_refactor {
            "Design: target shape, move/rename map, and behavior-preservation argument"
        } else if is_api {
            "Design: request/response contract, error cases, versioning impact"
        } else if is_data {
            "Design: schema change, backfill, and forward/backward compatibility"
        } else {
            "Design: smallest change that satisfies the goal; name alternatives rejected"
        },
        "design",
        &design_deps,
        "Design note approved before code changes (see approval row)",
        "Discard the design note",
        "Design names every file to change and why",
    ));
    steps.push(step(
        "implement",
        "Implement: the change itself, additive where possible",
        "implement",
        &["design"],
        "Compiles/typechecks; diff reviewed file by file",
        "git restore the touched files (checkpoint commit before starting)",
        "Behavior matches the design; no unrelated files in the diff",
    ));
    steps.push(step(
        "test",
        if is_bug {
            "Test: reproduction now passes; add regression test; run the affected suite"
        } else {
            "Test: new/updated tests for the changed behavior; run the affected suite"
        },
        "test",
        &["implement"],
        "Test output captured (pass counts, not just exit code)",
        "Revert test changes with the implementation",
        "New behavior covered; no previously-passing test regresses",
    ));
    // Parallel verification branches join at `verify`.
    let mut verify_deps: Vec<&str> = vec!["test"];
    if is_perf {
        steps.push(step(
            "benchmark",
            "Benchmark: before/after measurement on a representative workload",
            "verify",
            &["implement"],
            "Numbers recorded with machine + workload described",
            "Drop the benchmark harness if it was throwaway",
            "Improvement is measurable and no other path regressed",
        ));
        verify_deps.push("benchmark");
    }
    if is_security {
        steps.push(step(
            "security-review",
            "Security review: authz on every new path, secret handling, input validation",
            "verify",
            &["implement"],
            "Each new entry point checked for who may call it",
            "Revert to prior auth behavior",
            "No new unauthenticated or unvalidated path",
        ));
        verify_deps.push("security-review");
    }
    if is_ui {
        steps.push(step(
            "visual-check",
            "Visual check: exercise every changed screen/state, light and dark",
            "verify",
            &["implement"],
            "Screenshots or notes per state",
            "Restore prior layout/theme values",
            "No overlap, clipping, or unreadable contrast in any state",
        ));
        verify_deps.push("visual-check");
    }
    if is_docs || is_api {
        steps.push(step(
            "docs",
            "Docs: update user-facing docs/comments to match new behavior",
            "docs",
            &["implement"],
            "Docs diff reviewed against the code diff",
            "Revert doc edits",
            "No doc statement contradicts the shipped behavior",
        ));
        verify_deps.push("docs");
    }
    steps.push(step(
        "verify",
        "Verify: full suite + manual end-to-end pass against the original goal",
        "verify",
        &verify_deps,
        "Goal restated and checked item by item",
        "Checkpoint commit is the rollback point for the whole plan",
        "Goal demonstrably met; leftovers listed explicitly",
    ));
    steps
}

fn plan_to_json(goal: &str, steps: &[PlanStep], order: &[String]) -> String {
    let mut out = String::new();
    out.push_str("{\n");
    out.push_str(&format!("  \"goal\": \"{}\",\n", json_escape(goal)));
    out.push_str(&format!(
        "  \"topo_order\": [{}],\n",
        order
            .iter()
            .map(|id| format!("\"{}\"", json_escape(id)))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    out.push_str("  \"steps\": [\n");
    for (i, s) in steps.iter().enumerate() {
        out.push_str("    {\n");
        out.push_str(&format!("      \"id\": \"{}\",\n", json_escape(&s.id)));
        out.push_str(&format!(
            "      \"title\": \"{}\",\n",
            json_escape(&s.title)
        ));
        out.push_str(&format!("      \"kind\": \"{}\",\n", json_escape(&s.kind)));
        out.push_str(&format!(
            "      \"deps\": [{}],\n",
            s.deps
                .iter()
                .map(|d| format!("\"{}\"", json_escape(d)))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        out.push_str(&format!(
            "      \"checkpoint\": \"{}\",\n",
            json_escape(&s.checkpoint)
        ));
        out.push_str(&format!(
            "      \"rollback\": \"{}\",\n",
            json_escape(&s.rollback)
        ));
        out.push_str(&format!(
            "      \"acceptance\": \"{}\"\n",
            json_escape(&s.acceptance)
        ));
        out.push_str(if i + 1 == steps.len() {
            "    }\n"
        } else {
            "    },\n"
        });
    }
    out.push_str("  ]\n}\n");
    out
}

fn plan_to_markdown(goal: &str, steps: &[PlanStep], order: &[String]) -> String {
    let by_id: HashMap<&str, &PlanStep> = steps.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut out = format!("# Intent plan\n\nGoal: {goal}\n\n");
    out.push_str("Approve by replying `approve plan` (or edit this file / the JSON and re-run). ");
    out.push_str("Nothing executes until approved.\n\n");
    for (i, id) in order.iter().enumerate() {
        let s = by_id[id.as_str()];
        out.push_str(&format!("## {}. {} (`{}`)\n\n", i + 1, s.title, s.id));
        out.push_str(&format!(
            "- Depends on: {}\n",
            if s.deps.is_empty() {
                "—".to_string()
            } else {
                s.deps.join(", ")
            }
        ));
        out.push_str(&format!("- Checkpoint: {}\n", s.checkpoint));
        out.push_str(&format!("- Rollback: {}\n", s.rollback));
        out.push_str(&format!("- Acceptance: {}\n\n", s.acceptance));
    }
    out
}

pub fn intent_compiler(
    root: &Path,
    input: &str,
    active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let mut rows = Rows::new();
    let goal = {
        let from_input = input.trim();
        if !from_input.is_empty() {
            truncate(from_input, 300)
        } else if let Some((_, text)) = active {
            let first = text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("");
            if first.is_empty() {
                "Untitled goal (describe it as input)".to_string()
            } else {
                truncate(first, 300)
            }
        } else {
            "Untitled goal (describe it as input)".to_string()
        }
    };
    let steps = build_plan(&goal);
    let order = match topo_sort(&steps) {
        Ok(order) => order,
        Err(e) => {
            row(&mut rows, "Intent plan invalid", e);
            return rows;
        }
    };
    let dir = ludicrous_dir(root);
    let json_path = dir.join("intent-plan.json");
    let md_path = dir.join("intent-plan.md");
    let mut write_note = String::new();
    if let Err(e) = write_artifact(&json_path, &plan_to_json(&goal, &steps, &order)) {
        write_note = e;
    } else if let Err(e) = write_artifact(&md_path, &plan_to_markdown(&goal, &steps, &order)) {
        write_note = e;
    }

    row(
        &mut rows,
        format!("Intent plan: {}", truncate(&goal, 90)),
        format!("{} steps, DAG validated acyclic", steps.len()),
    );
    let by_id: HashMap<&str, &PlanStep> = steps.iter().map(|s| (s.id.as_str(), s)).collect();
    for (i, id) in order.iter().enumerate() {
        let s = by_id[id.as_str()];
        let deps = if s.deps.is_empty() {
            "no deps".to_string()
        } else {
            format!("after {}", s.deps.join("+"))
        };
        row(
            &mut rows,
            format!("{}. [{}] {}", i + 1, s.id, truncate(&s.title, 80)),
            format!(
                "{deps} · checkpoint: {} · rollback: {}",
                s.checkpoint, s.rollback
            ),
        );
    }
    if write_note.is_empty() {
        row(
            &mut rows,
            "Plan written",
            format!("{} and {}", json_path.display(), md_path.display()),
        );
    } else {
        row(&mut rows, "Plan NOT written", write_note);
    }
    row(
        &mut rows,
        "Approve to execute",
        "Reply `approve plan`, or edit intent-plan.md/.json first; nothing runs until approved. Checkpoint-commit before `implement` so rollback is one restore.",
    );
    rows
}

// ===========================================================================
// 2. Counterfactual branching — bounded snapshot timelines + manifest diffs.
// ===========================================================================

fn parse_timeline_request(input: &str) -> Vec<String> {
    let trimmed = input.trim();
    if trimmed.contains(';') {
        let names: Vec<String> = trimmed
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .take(4)
            .map(slugify)
            .collect();
        if names.len() >= 2 {
            // De-duplicate while preserving order.
            let mut seen = HashSet::new();
            return names
                .into_iter()
                .filter(|n| seen.insert(n.clone()))
                .collect();
        }
    }
    if let Ok(n) = trimmed.parse::<usize>() {
        let n = n.clamp(2, 4);
        return (0..n)
            .map(|i| format!("approach-{}", (b'a' + i as u8) as char))
            .collect();
    }
    if trimmed.is_empty() {
        return Vec::new(); // empty input = diff/rank existing, or default-create
    }
    // A single phrase: two timelines, the phrase vs. the baseline.
    vec![slugify(trimmed), "baseline".to_string()]
}

fn existing_timelines(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = match fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect(),
        Err(_) => Vec::new(),
    };
    names.sort();
    names
}

pub fn counterfactual_branching(
    root: &Path,
    input: &str,
    _active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let mut rows = Rows::new();
    let timelines_dir = ludicrous_dir(root).join("timelines");
    let existing = existing_timelines(&timelines_dir);
    let requested = parse_timeline_request(input);

    // Empty input + existing timelines => comparison mode, create nothing.
    let to_create: Vec<String> = if requested.is_empty() {
        if existing.is_empty() {
            vec![
                "approach-a".to_string(),
                "approach-b".to_string(),
                "approach-c".to_string(),
            ]
        } else {
            Vec::new()
        }
    } else {
        requested
    };

    if !to_create.is_empty() {
        let walk = walk_workspace(root, MAX_COPY_FILES, MAX_COPY_BYTES);
        let total_bytes: u64 = walk.files.iter().map(|f| f.2).sum();
        row(
            &mut rows,
            format!("Snapshotting {} timeline(s)", to_create.len()),
            format!(
                "{} files, {:.1} MiB (caps: {} files / {} MiB; skips .git, target, node_modules, .termed{})",
                walk.files.len(),
                total_bytes as f64 / (1024.0 * 1024.0),
                MAX_COPY_FILES,
                MAX_COPY_BYTES / (1024 * 1024),
                if walk.truncated {
                    "; TRUNCATED at cap"
                } else {
                    ""
                }
            ),
        );
        for name in &to_create {
            let dest = timelines_dir.join(name);
            if dest.exists() {
                row(
                    &mut rows,
                    format!("Timeline `{name}` already exists"),
                    "left untouched (never overwritten); rename or remove it manually to re-snapshot",
                );
                continue;
            }
            let mut manifest = Manifest::new();
            let mut copied = 0usize;
            let mut failed = 0usize;
            for (rel, abs, size) in &walk.files {
                let target = dest.join(rel);
                let ok = target
                    .parent()
                    .map(|p| fs::create_dir_all(p).is_ok())
                    .unwrap_or(false)
                    && fs::copy(abs, &target).is_ok();
                if ok {
                    copied += 1;
                    manifest.insert(rel.clone(), (*size, hash_file(abs)));
                } else {
                    failed += 1;
                }
            }
            let manifest_path = dest.join("manifest.tsv");
            let note = match write_artifact(&manifest_path, &manifest_to_tsv(&manifest)) {
                Ok(()) => format!("manifest: {}", manifest_path.display()),
                Err(e) => e,
            };
            row(
                &mut rows,
                format!("Timeline `{name}` created"),
                format!(
                    "{copied} files copied{} · {note}",
                    if failed > 0 {
                        format!(", {failed} failed")
                    } else {
                        String::new()
                    }
                ),
            );
        }
    }

    // Diff every timeline manifest against the current workspace and rank.
    let names = existing_timelines(&timelines_dir);
    if names.is_empty() {
        row(
            &mut rows,
            "No timelines",
            "pass e.g. `3` or `fast-path; safe-path` to create snapshots",
        );
        return rows;
    }
    let (workspace, ws_truncated) = manifest_of(root);
    let mut ranked: Vec<(i64, String, ManifestDiff, usize)> = Vec::new();
    for name in &names {
        let manifest_path = timelines_dir.join(name).join("manifest.tsv");
        let Ok(text) = fs::read_to_string(&manifest_path) else {
            row(
                &mut rows,
                format!("Timeline `{name}` has no manifest.tsv"),
                "skipped in ranking",
            );
            continue;
        };
        let manifest = manifest_from_tsv(&text);
        let diff = diff_manifests(&manifest, &workspace);
        let tests = count_test_files(manifest.keys().map(String::as_str));
        let changed = diff.added.len() + diff.removed.len() + diff.changed.len();
        // Heuristic: test presence is the strongest signal; divergence from
        // the snapshot counts as progress but with diminishing weight.
        let score = tests as i64 * 5 + (changed.min(50)) as i64;
        ranked.push((score, name.clone(), diff, tests));
    }
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    row(
        &mut rows,
        "Timeline ranking vs current workspace",
        format!(
            "score = 5×test-files + changed-files (capped 50){}",
            if ws_truncated {
                " · workspace walk truncated at cap"
            } else {
                ""
            }
        ),
    );
    for (i, (score, name, diff, tests)) in ranked.iter().enumerate() {
        row(
            &mut rows,
            format!("#{} `{name}` (score {score})", i + 1),
            format!(
                "workspace vs snapshot: +{} added, ~{} changed, -{} removed, {} unchanged · {tests} test files in snapshot",
                diff.added.len(),
                diff.changed.len(),
                diff.removed.len(),
                diff.unchanged
            ),
        );
        let sample: Vec<&str> = diff
            .changed
            .iter()
            .chain(diff.added.iter())
            .take(3)
            .map(String::as_str)
            .collect();
        if !sample.is_empty() {
            row(
                &mut rows,
                format!("  diverged in `{name}`"),
                sample.join(", "),
            );
        }
    }
    row(
        &mut rows,
        "Merge the winner manually",
        "No git worktrees are touched and nothing auto-merges: diff the winning timeline dir against the workspace (`diff -r`), copy the chosen files over yourself, run tests, then delete losing timeline dirs by hand.",
    );
    rows
}

// ===========================================================================
// 3. Proof-carrying edits — grade the current diff, evidence per file.
// ===========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grade {
    Verified,
    Partial,
    Unverified,
}

impl Grade {
    fn label(self) -> &'static str {
        match self {
            Grade::Verified => "VERIFIED",
            Grade::Partial => "PARTIAL",
            Grade::Unverified => "UNVERIFIED",
        }
    }
}

/// VERIFIED needs test evidence and no risky constructs introduced.
/// Risky introductions or a large untested change are UNVERIFIED.
fn grade_file(tests_exist: bool, risky_introduced: usize, added_lines: usize) -> Grade {
    if tests_exist && risky_introduced == 0 {
        Grade::Verified
    } else if risky_introduced > 2 || (!tests_exist && added_lines > 50) {
        Grade::Unverified
    } else {
        Grade::Partial
    }
}

const RISKY_PATTERNS: &[&str] = &[
    "unwrap(",
    "expect(",
    "panic!(",
    "todo!(",
    "unimplemented!(",
    "dbg!(",
    "TODO",
    "FIXME",
    "unsafe ",
];

fn count_risky(line: &str) -> usize {
    RISKY_PATTERNS.iter().filter(|p| line.contains(**p)).count()
}

/// Parse `git diff` patch text into per-file introduced-risky counts.
fn risky_by_file(patch: &str) -> BTreeMap<String, usize> {
    let mut map: BTreeMap<String, usize> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in patch.lines() {
        if let Some(rest) = line.strip_prefix("+++ b/") {
            current = Some(rest.trim().to_string());
        } else if line.starts_with('+') && !line.starts_with("+++") {
            if let Some(file) = &current {
                let n = count_risky(&line[1..]);
                if n > 0 {
                    *map.entry(file.clone()).or_insert(0) += n;
                }
            }
        }
    }
    map
}

/// Does test evidence exist for this changed file? A test/spec file whose
/// name shares the module stem, a tests/ tree, or inline #[test] in-file.
fn tests_exist_for(root: &Path, rel: &str, all_files: &[String]) -> bool {
    let stem = Path::new(rel)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if stem.is_empty() {
        return false;
    }
    let lower_rel = rel.to_ascii_lowercase();
    if lower_rel.contains("test") || lower_rel.contains("spec") {
        return true; // the changed file is itself a test
    }
    for f in all_files {
        let lower = f.to_ascii_lowercase();
        if (lower.contains("test") || lower.contains("spec")) && lower.contains(&stem) {
            return true;
        }
    }
    // Inline tests in the changed file itself (bounded read).
    if let Ok(text) = fs::read_to_string(root.join(rel)) {
        let head: String = text.chars().take(256 * 1024).collect();
        if head.contains("#[test]") || head.contains("#[cfg(test)]") {
            return true;
        }
    }
    false
}

pub fn proof_carrying_edits(
    root: &Path,
    _input: &str,
    _active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let mut rows = Rows::new();
    let numstat = match git(root, &["diff", "HEAD", "--numstat"]) {
        Ok(out) if out.status == Some(0) => out,
        Ok(out) => {
            row(
                &mut rows,
                "No git diff available",
                format!(
                    "`git diff HEAD` exited {:?}{}: {}",
                    out.status,
                    if out.timed_out { " (timed out)" } else { "" },
                    truncate(out.stderr.trim(), 160)
                ),
            );
            row(
                &mut rows,
                "How to use",
                "Make edits in a git repo, then re-run: each changed file is graded with its evidence. Nothing is committed or modified.",
            );
            return rows;
        }
        Err(e) => {
            row(&mut rows, "git unavailable", e);
            row(
                &mut rows,
                "How to use",
                "Install git / open a git repo, make edits, re-run for per-file proof grades.",
            );
            return rows;
        }
    };
    let status = git(root, &["status", "--porcelain"]).unwrap_or(CmdOut {
        status: None,
        stdout: String::new(),
        stderr: String::new(),
        timed_out: false,
        truncated: false,
    });
    let untracked: Vec<String> = status
        .stdout
        .lines()
        .filter_map(|l| l.strip_prefix("?? ").map(|p| p.trim().to_string()))
        .collect();

    #[derive(Default)]
    struct Change {
        added: usize,
        deleted: usize,
        untracked: bool,
    }
    let mut changes: BTreeMap<String, Change> = BTreeMap::new();
    for line in numstat.stdout.lines() {
        let mut parts = line.split('\t');
        if let (Some(add), Some(del), Some(path)) = (parts.next(), parts.next(), parts.next()) {
            changes.insert(
                path.trim().to_string(),
                Change {
                    added: add.parse().unwrap_or(0),
                    deleted: del.parse().unwrap_or(0),
                    untracked: false,
                },
            );
        }
    }
    for path in &untracked {
        if !path.ends_with('/') {
            changes.entry(path.clone()).or_insert(Change {
                added: 0,
                deleted: 0,
                untracked: true,
            });
        }
    }

    if changes.is_empty() {
        row(
            &mut rows,
            "No diff to prove",
            "Working tree matches HEAD (staged + unstaged + untracked all empty).",
        );
        row(
            &mut rows,
            "How to use",
            "Edit files, then re-run before committing: grades weigh test evidence, introduced unwrap/panic/TODO/unsafe, and change size. Cargo is never run here (too slow) — run your test suite for the final word.",
        );
        return rows;
    }

    let patch = git(root, &["diff", "HEAD"])
        .map(|o| o.stdout)
        .unwrap_or_default();
    let risky = risky_by_file(&patch);
    let walk = walk_workspace(root, MAX_COPY_FILES, MAX_COPY_BYTES);
    let all_files: Vec<String> = walk.files.iter().map(|f| f.0.clone()).collect();

    let mut counts = (0usize, 0usize, 0usize); // verified, partial, unverified
    let mut json_files = String::new();
    for (path, change) in &changes {
        let tests = tests_exist_for(root, path, &all_files);
        let risky_n = risky.get(path).copied().unwrap_or(0);
        let grade = grade_file(tests, risky_n, change.added);
        match grade {
            Grade::Verified => counts.0 += 1,
            Grade::Partial => counts.1 += 1,
            Grade::Unverified => counts.2 += 1,
        }
        row(
            &mut rows,
            format!("[{}] {path}", grade.label()),
            format!(
                "+{} -{}{} · tests: {} · risky introduced: {risky_n} (unwrap/expect/panic/TODO/unsafe scan)",
                change.added,
                change.deleted,
                if change.untracked {
                    " · untracked"
                } else {
                    ""
                },
                if tests { "present" } else { "none found" }
            ),
        );
        json_files.push_str(&format!(
            "    {{\"path\": \"{}\", \"grade\": \"{}\", \"added\": {}, \"deleted\": {}, \"untracked\": {}, \"tests_exist\": {}, \"risky_introduced\": {}}},\n",
            json_escape(path),
            grade.label(),
            change.added,
            change.deleted,
            change.untracked,
            tests,
            risky_n
        ));
    }
    let proof = format!(
        "{{\n  \"verified\": {},\n  \"partial\": {},\n  \"unverified\": {},\n  \"note\": \"evidence scan only; cargo/test suite not run\",\n  \"files\": [\n{}  ]\n}}\n",
        counts.0,
        counts.1,
        counts.2,
        json_files.trim_end_matches(",\n").to_string()
            + if json_files.is_empty() { "" } else { "\n" }
    );
    let proof_path = ludicrous_dir(root).join("proof.json");
    let note = match write_artifact(&proof_path, &proof) {
        Ok(()) => format!("written to {}", proof_path.display()),
        Err(e) => e,
    };
    row(
        &mut rows,
        format!(
            "Proof: {} VERIFIED · {} PARTIAL · {} UNVERIFIED",
            counts.0, counts.1, counts.2
        ),
        format!(
            "{note} · diagnostics-style scan only — run the real test suite before trusting VERIFIED"
        ),
    );
    rows
}

// ===========================================================================
// 6. Adversarial twin — attack the active file / diff.
// ===========================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
struct Finding {
    severity: u8, // 3 high, 2 medium, 1 low
    line: usize,
    kind: String,
    detail: String,
}

fn severity_label(sev: u8) -> &'static str {
    match sev {
        3 => "HIGH",
        2 => "MED",
        _ => "LOW",
    }
}

/// Heuristic line scan for panic paths, injection, and unbounded work.
/// Pure function of the text so it is unit-testable.
fn adversarial_scan(text: &str) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let lineno = idx + 1;
        let code = line.trim();
        if code.starts_with("//") || code.starts_with('#') {
            continue;
        }
        let mut push = |severity: u8, kind: &str, detail: &str| {
            findings.push(Finding {
                severity,
                line: lineno,
                kind: kind.to_string(),
                detail: format!("{detail} — `{}`", truncate(code, 90)),
            });
        };
        if code.contains(".unwrap()") || code.contains(".expect(") {
            push(
                2,
                "panic-path",
                "unwrap/expect panics on None/Err; adversarial input reaches it",
            );
        }
        if code.contains("panic!(") || code.contains("todo!(") || code.contains("unimplemented!(") {
            push(2, "panic-path", "explicit panic reachable from this line");
        }
        // Indexing: `name[...]` but not attributes #[...], slices in types
        // like &[u8], or vec![...] literals.
        // Check every `[`, not just the first: a signature like
        // `fn f(xs: &[u8]) { xs[0] }` has a type bracket before the index.
        let mut indexing = false;
        for (pos, _) in code.match_indices('[') {
            let before = &code[..pos];
            let prev = before.chars().last();
            let is_attr = before.trim_end().ends_with('#');
            let is_macro = before.trim_end().ends_with('!');
            if !is_attr
                && !is_macro
                && matches!(prev, Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == ')' || c == ']')
            {
                indexing = true;
                break;
            }
        }
        if indexing {
            push(
                2,
                "panic-path",
                "indexing panics out-of-bounds; empty/short input is the attack",
            );
        }
        // Division / remainder by a non-literal.
        for op in ['/', '%'] {
            if let Some(pos) = code.find(op) {
                let after = code[pos + 1..].trim_start();
                let next = after.chars().next();
                let prev_ok = !code[..pos].trim_end().ends_with(['/', '*', '=']); // not comment/compound
                if prev_ok
                    && matches!(next, Some(c) if c.is_ascii_alphabetic() || c == '_')
                    && !after.starts_with('/')
                {
                    push(
                        3,
                        "div-zero",
                        "division/remainder by a variable: zero divisor panics (integers)",
                    );
                    break;
                }
            }
        }
        if code.contains("unsafe ") || code.contains("unsafe{") {
            push(
                3,
                "unsafe",
                "unsafe block: memory safety is on you, attacker controls inputs",
            );
        }
        if (code.contains("Command::new") || code.contains("process::Command"))
            && (code.contains("format!") || code.contains('+'))
        {
            push(
                3,
                "injection",
                "command built from formatted/concatenated strings",
            );
        }
        if code.contains("format!")
            && (code.to_ascii_uppercase().contains("SELECT")
                || code.to_ascii_uppercase().contains("INSERT")
                || code.to_ascii_uppercase().contains("DELETE FROM"))
        {
            push(
                3,
                "injection",
                "SQL built with format!: classic injection shape; use bound parameters",
            );
        }
        // `vec![value; count]` sizes the allocation by `count`; a plain
        // `vec![1, 2];` statement must not match.
        let vec_repeat = code
            .split_once("vec![")
            .and_then(|(_, rest)| rest.split(']').next())
            .is_some_and(|inside| inside.contains(';'));
        if code.contains("with_capacity(") || code.contains(".repeat(") || vec_repeat {
            push(
                2,
                "unbounded-alloc",
                "allocation sized by a value: huge input = OOM",
            );
        }
        if code.contains("read_to_string") || code.contains("read_to_end") {
            push(
                1,
                "unbounded-alloc",
                "reads whole input into memory with no cap",
            );
        }
        if code.contains(".parse::<") && code.contains("unwrap") {
            push(2, "panic-path", "parse().unwrap() on untrusted text");
        }
        if code.contains("as usize") || code.contains("as u32") || code.contains("as i32") {
            push(
                1,
                "truncation",
                "narrowing `as` cast silently truncates/wraps",
            );
        }
    }
    findings.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.line.cmp(&b.line))
    });
    findings
}

/// Extract `fn name(params)` signatures (single-line heuristic).
fn fn_signatures(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let code = line.trim();
        let Some(fn_pos) = code.find("fn ") else {
            continue;
        };
        let rest = &code[fn_pos + 3..];
        let Some(paren) = rest.find('(') else {
            continue;
        };
        let name = rest[..paren]
            .trim()
            .trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        if name.is_empty()
            || !name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        {
            continue;
        }
        let Some(close) = rest[paren..].find(')') else {
            continue;
        };
        let params_str = &rest[paren + 1..paren + close];
        let mut params = Vec::new();
        for param in params_str.split(',') {
            let param = param.trim();
            if param.is_empty() || param.contains("self") {
                continue;
            }
            if let Some((pname, ptype)) = param.split_once(':') {
                params.push((pname.trim().to_string(), ptype.trim().to_string()));
            }
        }
        out.push((name.to_string(), params));
        if out.len() >= 40 {
            break;
        }
    }
    out
}

fn edge_cases_for_type(ty: &str) -> &'static str {
    let t = ty.replace(' ', "");
    if t.contains("str") || t.contains("String") {
        "\"\", \"\\0\", 1MiB of 'a', invalid-UTF8 bytes, \"../..\", RTL/emoji, lone surrogate"
    } else if t.starts_with('u') || t.contains("usize") {
        "0, 1, MAX, MAX-1 (overflow on +1)"
    } else if t.starts_with('i') || t.contains("isize") {
        "0, -1, MIN, MAX (overflow / abs(MIN))"
    } else if t.contains("f64") || t.contains("f32") {
        "0.0, -0.0, NaN, ±inf, 1e308"
    } else if t.contains("bool") {
        "true, false (both branches)"
    } else if t.contains("Vec") || t.contains('[') {
        "empty, 1 element, 10^7 elements, duplicate-heavy"
    } else if t.contains("Option") {
        "None, Some(edge value of inner type)"
    } else if t.contains("Path") {
        "\"\", \"..\", \"/dev/null\", symlink loop, 4096-char path, non-UTF8 name"
    } else if t.contains("HashMap") || t.contains("BTreeMap") {
        "empty, missing key, hash-colliding keys"
    } else {
        "default/empty value, maximum-size value"
    }
}

pub fn adversarial_twin(
    root: &Path,
    input: &str,
    active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let mut rows = Rows::new();
    // Source priority: active buffer, then git diff additions, then input.
    let (source_label, text) = if let Some((path, text)) = active {
        if !text.trim().is_empty() {
            (format!("active file {}", path.display()), text.to_string())
        } else {
            (String::new(), String::new())
        }
    } else {
        (String::new(), String::new())
    };
    let (source_label, text) = if !text.is_empty() {
        (source_label, text)
    } else if let Ok(out) = git(root, &["diff", "HEAD"]) {
        let added: Vec<&str> = out
            .stdout
            .lines()
            .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
            .map(|l| &l[1..])
            .collect();
        if added.is_empty() {
            (String::new(), String::new())
        } else {
            ("git diff additions".to_string(), added.join("\n"))
        }
    } else {
        (String::new(), String::new())
    };
    let (source_label, text) = if !text.is_empty() {
        (source_label, text)
    } else if !input.trim().is_empty() {
        ("input text".to_string(), input.to_string())
    } else {
        (source_label, text)
    };

    if text.trim().is_empty() {
        row(
            &mut rows,
            "Adversarial twin: nothing to attack",
            "Open a file, make a diff, or pass code as input.",
        );
        return rows;
    }
    let capped: String = text.chars().take(512 * 1024).collect();
    let findings = adversarial_scan(&capped);
    let signatures = fn_signatures(&capped);

    let mut report =
        format!("# Adversarial report\n\nSource: {source_label}\n\n## Findings (ranked)\n\n");
    for f in &findings {
        report.push_str(&format!(
            "- [{}] line {} {}: {}\n",
            severity_label(f.severity),
            f.line,
            f.kind,
            f.detail
        ));
    }
    report.push_str("\n## Fuzz / edge-case inputs per function\n\n");
    for (name, params) in &signatures {
        if params.is_empty() {
            report.push_str(&format!(
                "- `{name}()`: call repeatedly / concurrently; check idempotence\n"
            ));
        } else {
            let cases: Vec<String> = params
                .iter()
                .map(|(pname, ptype)| {
                    format!("{pname}: {ptype} ∈ {{{}}}", edge_cases_for_type(ptype))
                })
                .collect();
            report.push_str(&format!("- `{name}`: {}\n", cases.join("; ")));
        }
    }
    let report_path = ludicrous_dir(root).join("adversarial.md");
    let note = match write_artifact(&report_path, &report) {
        Ok(()) => format!("report: {}", report_path.display()),
        Err(e) => e,
    };

    let highs = findings.iter().filter(|f| f.severity == 3).count();
    row(
        &mut rows,
        format!("Adversarial twin vs {source_label}"),
        format!(
            "{} findings ({highs} HIGH) · {} functions fuzz-listed · {note}",
            findings.len(),
            signatures.len()
        ),
    );
    for f in findings.iter().take(30) {
        row(
            &mut rows,
            format!("[{}] L{} {}", severity_label(f.severity), f.line, f.kind),
            truncate(&f.detail, 160),
        );
    }
    if findings.is_empty() {
        row(
            &mut rows,
            "No panic/injection/alloc shapes found",
            "Heuristic scan only — the fuzz inputs below are still worth running.",
        );
    }
    for (name, params) in signatures.iter().take(15) {
        let hint = if params.is_empty() {
            "call repeatedly/concurrently; check idempotence".to_string()
        } else {
            params
                .iter()
                .map(|(pname, ptype)| format!("{pname} ({ptype}): {}", edge_cases_for_type(ptype)))
                .collect::<Vec<_>>()
                .join(" · ")
        };
        row(&mut rows, format!("Fuzz `{name}`"), truncate(&hint, 200));
    }
    rows
}

// ===========================================================================
// 19. Self-healing build — run the check, diagnose, propose (never apply).
// ===========================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
struct BuildError {
    location: String,
    code: String,
    message: String,
}

/// Parse rustc `--message-format=short`-ish, tsc, and Python tracebacks,
/// plus a generic `error:` fallback. Pure; unit-tested.
fn parse_build_errors(output: &str) -> Vec<BuildError> {
    let mut errors: Vec<BuildError> = Vec::new();
    let mut pending_location = String::new();
    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        // rustc: `src/main.rs:3:5: error[E0308]: mismatched types`
        //    or `error[E0308]: ...` followed by ` --> src/main.rs:3:5`
        if let Some(rest) = line.strip_prefix("-->") {
            pending_location = rest.trim().to_string();
            if let Some(last) = errors.last_mut() {
                if last.location.is_empty() {
                    last.location = pending_location.clone();
                }
            }
            continue;
        }
        // tsc lines also contain ": error" — let their branch below win.
        if (line.contains(": error") || line.starts_with("error")) && !line.contains("): error TS")
        {
            let (location, rest) = match line.find(": error") {
                Some(pos) if !line.starts_with("error") => {
                    (line[..pos].to_string(), &line[pos + 2..])
                }
                _ => (pending_location.clone(), line),
            };
            // rest looks like `error[E0308]: message` or `error: message`
            let code = if let Some(open) = rest.find('[') {
                rest[open + 1..].split(']').next().unwrap_or("").to_string()
            } else {
                String::new()
            };
            let message = rest
                .splitn(2, ": ")
                .nth(1)
                .unwrap_or(rest)
                .trim()
                .to_string();
            errors.push(BuildError {
                location,
                code,
                message,
            });
            continue;
        }
        // tsc: `src/a.ts(3,5): error TS2322: Type 'x' is not assignable...`
        if line.contains("): error TS") {
            let (location, rest) = line.split_once("): ").unwrap_or((line, ""));
            let code = rest
                .split(':')
                .next()
                .unwrap_or("")
                .trim()
                .trim_start_matches("error ")
                .to_string();
            let message = rest
                .splitn(2, ": ")
                .nth(1)
                .unwrap_or(rest)
                .trim()
                .to_string();
            errors.push(BuildError {
                location: format!("{location})"),
                code,
                message,
            });
            continue;
        }
        // Python: `  File "app.py", line 3` then `SyntaxError: ...`
        if let Some(rest) = line.strip_prefix("File \"") {
            pending_location = rest
                .replace("\", line ", ":")
                .trim_end_matches('"')
                .to_string();
            continue;
        }
        if (line.contains("Error:") || line.contains("Error ")) && !line.starts_with("error") {
            let (kind, message) = line.split_once(':').unwrap_or((line, ""));
            if kind.ends_with("Error") {
                errors.push(BuildError {
                    location: pending_location.clone(),
                    code: kind.trim().to_string(),
                    message: message.trim().to_string(),
                });
            }
        }
        if errors.len() >= 50 {
            break;
        }
    }
    errors
}

/// Minimal-fix proposal per error class. Advice only — never applied.
fn propose_fix(error: &BuildError) -> &'static str {
    let m = error.message.to_ascii_lowercase();
    let code = error.code.as_str();
    if code == "E0308" || m.contains("mismatched types") || m.contains("not assignable") {
        "Align the types at this site: convert explicitly (From/Into, parse, or cast) rather than changing the callee's signature blindly."
    } else if code == "E0425"
        || code == "E0433"
        || m.contains("cannot find")
        || m.contains("not found in this scope")
        || m.contains("cannot find name")
    {
        "Missing name/import: add the `use`/import, fix the typo, or check the item is pub and in the dependency's features."
    } else if code.starts_with("E0382")
        || m.contains("borrow of moved")
        || m.contains("use of moved")
    {
        "Value moved earlier: clone at the move site, borrow instead, or reorder so the last use is the move."
    } else if m.contains("cannot borrow") || m.contains("borrowed as mutable") {
        "Split the borrow: copy the needed value out, use indices, or restructure with split_at_mut / a temporary."
    } else if code == "E0599"
        || m.contains("no method named")
        || m.contains("no field")
        || m.contains("missing field")
    {
        "API shape mismatch: check the type's actual methods/fields (version drift?) and add the missing field or correct the name."
    } else if m.contains("unused") {
        "Remove the unused item or prefix with `_`; if it must stay, add a targeted #[allow(...)] with a reason."
    } else if code == "SyntaxError"
        || m.contains("syntax")
        || m.contains("expected") && m.contains("found")
    {
        "Syntax: check brackets/quotes/indentation on and above this line; the parser often reports one line late."
    } else if code == "ModuleNotFoundError"
        || m.contains("no module named")
        || m.contains("cannot find module")
    {
        "Install/declare the dependency (Cargo.toml / package.json / pyproject) or fix the import path; verify the venv/node_modules is the one being run."
    } else if m.contains("lifetime") || code.starts_with("E0106") || code.starts_with("E0495") {
        "Lifetime: return an owned value, tie the output lifetime to an input, or clone at the boundary."
    } else if m.contains("trait bound") || code == "E0277" {
        "Missing trait impl/bound: derive or implement the trait, or add the bound where the generic is declared."
    } else {
        "Read the first error only, fix that one site minimally, re-run; later errors are often cascades."
    }
}

struct BuildSystem {
    name: &'static str,
    program: &'static str,
    args: Vec<String>,
    verify: String,
}

fn detect_build_system(root: &Path) -> Option<BuildSystem> {
    if root.join("Cargo.toml").is_file() {
        return Some(BuildSystem {
            name: "Cargo",
            program: "cargo",
            args: vec!["check".into(), "--message-format=short".into()],
            verify: "cargo check".to_string(),
        });
    }
    if root.join("package.json").is_file() {
        let pkg = fs::read_to_string(root.join("package.json")).unwrap_or_default();
        for script in ["check", "typecheck", "build"] {
            if pkg.contains(&format!("\"{script}\"")) {
                return Some(BuildSystem {
                    name: "npm",
                    program: "npm",
                    args: vec!["run".into(), script.into()],
                    verify: format!("npm run {script}"),
                });
            }
        }
        if root.join("tsconfig.json").is_file() {
            return Some(BuildSystem {
                name: "TypeScript",
                program: "npx",
                args: vec!["tsc".into(), "--noEmit".into()],
                verify: "npx tsc --noEmit".to_string(),
            });
        }
        return Some(BuildSystem {
            name: "npm",
            program: "npm",
            args: vec!["test".into()],
            verify: "npm test".to_string(),
        });
    }
    if root.join("pyproject.toml").is_file() || root.join("setup.py").is_file() {
        let pyproject = fs::read_to_string(root.join("pyproject.toml")).unwrap_or_default();
        if pyproject.contains("ruff") {
            return Some(BuildSystem {
                name: "Python (ruff)",
                program: "python3",
                args: vec!["-m".into(), "ruff".into(), "check".into(), ".".into()],
                verify: "python3 -m ruff check .".to_string(),
            });
        }
        return Some(BuildSystem {
            name: "Python",
            program: "python3",
            args: vec!["-m".into(), "compileall".into(), "-q".into(), ".".into()],
            verify: "python3 -m compileall -q .".to_string(),
        });
    }
    None
}

pub fn self_healing_build(
    root: &Path,
    _input: &str,
    _active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let mut rows = Rows::new();
    let Some(system) = detect_build_system(root) else {
        row(
            &mut rows,
            "Self-healing build: no build system detected",
            "Looked for Cargo.toml, package.json, pyproject.toml/setup.py in the workspace root. Open the project root or add one of those manifests.",
        );
        return rows;
    };
    let arg_refs: Vec<&str> = system.args.iter().map(String::as_str).collect();
    row(
        &mut rows,
        format!("Self-healing build: {} check", system.name),
        format!(
            "running `{} {}` (cap {}s, output capped; fixes are proposed, never auto-applied)",
            system.program,
            system.args.join(" "),
            BUILD_TIMEOUT.as_secs()
        ),
    );
    let out = match run_bounded(
        system.program,
        &arg_refs,
        root,
        BUILD_TIMEOUT,
        BUILD_OUTPUT_CAP,
    ) {
        Ok(out) => out,
        Err(e) => {
            row(
                &mut rows,
                format!("Check command unavailable: `{}`", system.program),
                format!(
                    "{e}. Install the {} toolchain or fix PATH, then re-run; verify with `{}`.",
                    system.name, system.verify
                ),
            );
            return rows;
        }
    };

    let dir = ludicrous_dir(root);
    let state_path = dir.join("self-healing-state.txt");
    if out.timed_out {
        row(
            &mut rows,
            "Check timed out",
            format!(
                "killed after {}s; run `{}` in a terminal to see where it hangs, or narrow the check (single package/target).",
                BUILD_TIMEOUT.as_secs(),
                system.verify
            ),
        );
        return rows;
    }
    if out.status == Some(0) {
        let _ = write_artifact(&state_path, "healthy\n");
        row(
            &mut rows,
            "Build healthy ✓",
            format!("`{}` exited 0. Loop state reset.", system.verify),
        );
        return rows;
    }

    let combined = format!("{}\n{}", out.stdout, out.stderr);
    let errors = parse_build_errors(&combined);
    // Loop bookkeeping: same error signature across runs = stuck; cap at 3.
    let signature = {
        let mut sig_src = String::new();
        for e in errors.iter().take(10) {
            sig_src.push_str(&e.code);
            sig_src.push_str(&e.location);
        }
        if sig_src.is_empty() {
            sig_src = truncate(combined.trim(), 200);
        }
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for b in sig_src.bytes() {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        format!("{hash:016x}")
    };
    let prior = fs::read_to_string(&state_path).unwrap_or_default();
    let mut prior_parts = prior.split_whitespace();
    let prior_sig = prior_parts.next().unwrap_or("");
    let prior_count: usize = prior_parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    let iteration = if prior_sig == signature {
        prior_count + 1
    } else {
        1
    };
    let _ = write_artifact(&state_path, &format!("{signature} {iteration}\n"));

    row(
        &mut rows,
        format!(
            "Check failed (exit {:?}) — heal iteration {iteration}/3",
            out.status
        ),
        format!(
            "{} parsed error(s){}. Apply ONE proposed fix yourself, then re-run; stop at 3 iterations or if the signature repeats unchanged.",
            errors.len(),
            if out.truncated {
                ", output truncated at cap"
            } else {
                ""
            }
        ),
    );
    if iteration >= 3 {
        row(
            &mut rows,
            "Heal loop exhausted",
            "Same failure signature 3 times: stop guessing, read the full compiler output in a terminal and fix the root cause manually.",
        );
    }
    if errors.is_empty() {
        let tail: Vec<&str> = combined.lines().rev().take(5).collect();
        row(
            &mut rows,
            "No structured errors parsed",
            format!(
                "last output: {}",
                truncate(&tail.into_iter().rev().collect::<Vec<_>>().join(" | "), 220)
            ),
        );
    }
    let mut report = format!(
        "# Self-healing build report\n\nCommand: `{}` (exit {:?}, iteration {iteration}/3)\n\n",
        system.verify, out.status
    );
    for error in errors.iter().take(20) {
        let fix = propose_fix(error);
        row(
            &mut rows,
            format!(
                "{}{}",
                if error.location.is_empty() {
                    "error".to_string()
                } else {
                    error.location.clone()
                },
                if error.code.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", error.code)
                }
            ),
            format!("{} → fix: {}", truncate(&error.message, 110), fix),
        );
        report.push_str(&format!(
            "- {} [{}] {}\n  - Proposed fix: {fix}\n",
            error.location, error.code, error.message
        ));
    }
    report.push_str(&format!(
        "\nVerify after applying a fix: `{}`\n",
        system.verify
    ));
    let report_path = dir.join("self-healing.md");
    let note = match write_artifact(&report_path, &report) {
        Ok(()) => format!("report: {}", report_path.display()),
        Err(e) => e,
    };
    row(
        &mut rows,
        "Verify command",
        format!("`{}` · {note} · no files were modified", system.verify),
    );
    rows
}

// ===========================================================================
// Tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(entries: &[(&str, u64, &str)]) -> Manifest {
        entries
            .iter()
            .map(|(rel, size, hash)| (rel.to_string(), (*size, hash.to_string())))
            .collect()
    }

    #[test]
    fn dag_topo_orders_dependencies_first() {
        let steps = build_plan("fix the crash bug in rendering");
        let order = topo_sort(&steps).expect("plan DAG is acyclic");
        let pos = |id: &str| order.iter().position(|o| o == id).unwrap();
        assert!(pos("explore") < pos("reproduce"));
        assert!(pos("reproduce") < pos("design"));
        assert!(pos("design") < pos("implement"));
        assert!(pos("implement") < pos("test"));
        assert!(pos("test") < pos("verify"));
        assert!(pos("visual-check") < pos("verify"));
        assert_eq!(order.len(), steps.len());
    }

    #[test]
    fn dag_topo_rejects_cycle_and_unknown_dep() {
        let cyclic = vec![
            step("a", "A", "x", &["b"], "", "", ""),
            step("b", "B", "x", &["a"], "", "", ""),
        ];
        assert!(topo_sort(&cyclic).unwrap_err().contains("cycle"));
        let unknown = vec![step("a", "A", "x", &["nope"], "", "", "")];
        assert!(topo_sort(&unknown).unwrap_err().contains("unknown"));
    }

    #[test]
    fn manifest_diff_classifies_changes() {
        let old = manifest(&[("a.rs", 10, "aa"), ("b.rs", 5, "bb"), ("gone.rs", 1, "gg")]);
        let new = manifest(&[("a.rs", 10, "aa"), ("b.rs", 6, "bc"), ("new.rs", 2, "nn")]);
        let diff = diff_manifests(&old, &new);
        assert_eq!(diff.added, vec!["new.rs"]);
        assert_eq!(diff.removed, vec!["gone.rs"]);
        assert_eq!(diff.changed, vec!["b.rs"]);
        assert_eq!(diff.unchanged, 1);
        // TSV round-trip preserves the manifest.
        assert_eq!(manifest_from_tsv(&manifest_to_tsv(&old)), old);
    }

    #[test]
    fn proof_grading_rules() {
        assert_eq!(grade_file(true, 0, 10), Grade::Verified);
        assert_eq!(grade_file(true, 1, 10), Grade::Partial);
        assert_eq!(grade_file(false, 0, 10), Grade::Partial);
        assert_eq!(grade_file(false, 0, 200), Grade::Unverified);
        assert_eq!(grade_file(true, 5, 10), Grade::Unverified);
    }

    #[test]
    fn risky_scan_reads_patch_additions_only() {
        let patch = "--- a/x.rs\n+++ b/x.rs\n-let a = b.unwrap();\n+let a = b.unwrap();\n+// TODO later\n context panic!(\n";
        let risky = risky_by_file(patch);
        assert_eq!(risky.get("x.rs"), Some(&2));
    }

    #[test]
    fn adversarial_scan_finds_panic_and_injection_shapes() {
        let code = "\
fn f(xs: &[u8], n: usize) -> u8 {
    let a = xs[0];
    let b = 10 / n;
    let c = parse_it().unwrap();
    let q = format!(\"SELECT * FROM t WHERE id = {}\", n);
    a
}
#[test]
fn t() { let v = vec![1, 2]; }
";
        let findings = adversarial_scan(code);
        let kinds: Vec<&str> = findings.iter().map(|f| f.kind.as_str()).collect();
        assert!(kinds.contains(&"panic-path"), "kinds: {kinds:?}");
        assert!(kinds.contains(&"div-zero"), "kinds: {kinds:?}");
        assert!(kinds.contains(&"injection"), "kinds: {kinds:?}");
        // Sorted by severity descending; attribute/vec! lines are not indexing.
        assert!(findings.windows(2).all(|w| w[0].severity >= w[1].severity));
        assert!(findings.iter().all(|f| f.line != 8 && f.line != 9));
        let sigs = fn_signatures(code);
        assert_eq!(sigs[0].0, "f");
        assert_eq!(sigs[0].1.len(), 2);
        assert!(edge_cases_for_type("usize").contains('0'));
        assert!(edge_cases_for_type("&str").contains("1MiB"));
    }

    #[test]
    fn error_parsing_rust_tsc_python() {
        let rust = "src/main.rs:3:5: error[E0308]: mismatched types\nerror[E0425]: cannot find value `x` in this scope\n --> src/lib.rs:9:1\n";
        let errors = parse_build_errors(rust);
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0].location, "src/main.rs:3:5");
        assert_eq!(errors[0].code, "E0308");
        assert_eq!(errors[1].location, "src/lib.rs:9:1");
        assert!(propose_fix(&errors[0]).contains("types"));
        assert!(propose_fix(&errors[1]).contains("import"));

        let tsc = parse_build_errors(
            "src/a.ts(3,5): error TS2322: Type 'string' is not assignable to type 'number'.",
        );
        assert_eq!(tsc.len(), 1);
        assert_eq!(tsc[0].code, "TS2322");

        let py = parse_build_errors(
            "  File \"app.py\", line 3\n    x = (\nSyntaxError: '(' was never closed",
        );
        assert_eq!(py.len(), 1);
        assert_eq!(py[0].code, "SyntaxError");
        assert_eq!(py[0].location, "app.py:3");
    }

    #[test]
    fn timeline_request_parsing() {
        assert_eq!(parse_timeline_request("3").len(), 3);
        assert_eq!(parse_timeline_request("99").len(), 4);
        assert_eq!(parse_timeline_request("1").len(), 2);
        assert_eq!(
            parse_timeline_request("fast path; Safe Path"),
            vec!["fast-path".to_string(), "safe-path".to_string()]
        );
        assert!(parse_timeline_request("").is_empty());
    }

    #[test]
    fn intent_plan_tailors_steps_by_keyword() {
        let ids: Vec<String> = build_plan("add auth token security check")
            .iter()
            .map(|s| s.id.clone())
            .collect();
        assert!(ids.contains(&"security-review".to_string()));
        let plain: Vec<String> = build_plan("add a greeting")
            .iter()
            .map(|s| s.id.clone())
            .collect();
        assert!(!plain.contains(&"reproduce".to_string()));
        assert_eq!(plain.first().map(String::as_str), Some("explore"));
        assert_eq!(plain.last().map(String::as_str), Some("verify"));
    }
}
