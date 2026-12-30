//! Ludicrous repo intelligence (Packet B): semantic time machine, living
//! specification, whole-repo refactor preview, bug oracle, architecture
//! cartographer.
//!
//! Standalone, `std` only. Every scan is bounded (file/byte/commit caps,
//! `target`/`.git`/`node_modules` skipped), git is invoked read-only via
//! `Command`, there is no network access, and the only writes are reports
//! under `<root>/.termed/ludicrous/`. Rows are `(title, hint)` pairs.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;

const MAX_FILES: usize = 2_000;
const MAX_FILE_BYTES: u64 = 512_000;
const MAX_GIT_BYTES: usize = 2_000_000;
const MAX_COMMITS: usize = 500;
const SKIP_DIRS: &[&str] = &[
    "target",
    ".git",
    "node_modules",
    ".termed",
    ".hg",
    ".svn",
    "dist",
    "build",
    ".next",
    "__pycache__",
    "vendor",
    ".venv",
    "venv",
];
const CODE_EXTS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "go", "java", "cs", "c", "h", "cpp", "cc",
    "hpp", "rb", "php", "swift", "kt", "kts", "scala", "lua", "sh",
];
const TEXT_EXTS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "go", "java", "cs", "c", "h", "cpp", "cc",
    "hpp", "rb", "php", "swift", "kt", "kts", "scala", "lua", "sh", "md", "toml", "json", "yaml",
    "yml", "txt", "html", "css",
];

// ---------------------------------------------------------------------------
// Shared bounded-scan helpers
// ---------------------------------------------------------------------------

fn ext_of(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

fn rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Bounded recursive walk. Skips heavy/vendor dirs, symlinks and oversize
/// files; returns at most `cap` files with an allowed extension, sorted.
fn walk_files(root: &Path, exts: &[&str], cap: usize) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut stack: Vec<PathBuf> = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if out.len() >= cap {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        // Push dirs reversed so traversal is deterministic/alphabetical.
        for path in paths.into_iter().rev() {
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if !SKIP_DIRS.contains(&name.as_str()) && !name.starts_with('.') {
                    stack.push(path);
                }
            } else if meta.is_file()
                && meta.len() <= MAX_FILE_BYTES
                && exts.contains(&ext_of(&path).as_str())
                && out.len() < cap
            {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

fn read_text(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_FILE_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.iter().take(8192).any(|b| *b == 0) {
        return None; // binary
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Read-only git invocation, output capped. `None` when git/repo unavailable.
fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    if s.len() > MAX_GIT_BYTES {
        s.truncate(MAX_GIT_BYTES);
        while !s.is_char_boundary(s.len()) {
            s.pop();
        }
    }
    Some(s)
}

fn write_report(root: &Path, name: &str, content: &str) -> Option<PathBuf> {
    let dir = root.join(".termed").join("ludicrous");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(name);
    std::fs::write(&path, content).ok()?;
    Some(path)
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
    let s = s.trim();
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

const STOPWORDS: &[&str] = &[
    "the", "a", "an", "and", "or", "of", "to", "in", "for", "with", "on", "is", "it", "this",
    "that", "when", "why", "what", "how", "did", "was", "were", "add", "fix",
];

/// Lowercase alphanumeric/underscore tokens, stopwords and 1-char tokens cut.
fn tokenize(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for tok in text
        .to_ascii_lowercase()
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
    {
        if tok.len() >= 2 && !STOPWORDS.contains(&tok) && seen.insert(tok.to_string()) {
            out.push(tok.to_string());
        }
    }
    out
}

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' || c == '$' => {}
        _ => return false,
    }
    s.len() >= 2
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

// ---------------------------------------------------------------------------
// 4. Semantic time machine
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
struct Commit {
    hash: String,
    date: String,
    subject: String,
    body: String,
    files: Vec<String>,
}

/// Weighted token overlap: subject 3, changed files 2, body 1, exact phrase
/// bonus 5, plus a small recency term so ties break toward newer commits.
fn score_commit(
    query_tokens: &[String],
    phrase: &str,
    subject: &str,
    body: &str,
    files: &[String],
    recency_index: usize,
) -> f64 {
    if query_tokens.is_empty() {
        return 0.0;
    }
    let subject_l = subject.to_ascii_lowercase();
    let body_l = body.to_ascii_lowercase();
    let files_l = files.join(" ").to_ascii_lowercase();
    let mut score = 0.0f64;
    for tok in query_tokens {
        if subject_l.contains(tok.as_str()) {
            score += 3.0;
        }
        if files_l.contains(tok.as_str()) {
            score += 2.0;
        }
        if body_l.contains(tok.as_str()) {
            score += 1.0;
        }
    }
    if phrase.len() >= 4 && (subject_l.contains(phrase) || body_l.contains(phrase)) {
        score += 5.0;
    }
    if score > 0.0 {
        score += 1.0 / (1.0 + recency_index as f64 / 50.0);
    }
    score
}

fn parse_commits(root: &Path) -> Vec<Commit> {
    let limit = format!("-n{MAX_COMMITS}");
    let Some(log) = git(
        root,
        &[
            "log",
            &limit,
            "--date=short",
            "--pretty=format:%H%x1f%ad%x1f%s%x1f%b%x1e",
        ],
    ) else {
        return Vec::new();
    };
    // Second pass for changed files, keyed by hash.
    let mut files_by_hash: HashMap<String, Vec<String>> = HashMap::new();
    if let Some(names) = git(
        root,
        &["log", &limit, "--name-only", "--pretty=format:%H%x1f"],
    ) {
        let mut current: Option<String> = None;
        for line in names.lines() {
            if let Some(hash) = line.strip_suffix('\u{1f}')
                && hash.len() >= 7
                && hash.chars().all(|c| c.is_ascii_hexdigit())
            {
                current = Some(hash.to_string());
                files_by_hash.entry(hash.to_string()).or_default();
                continue;
            }
            let line = line.trim();
            if !line.is_empty()
                && let Some(h) = &current
                && let Some(v) = files_by_hash.get_mut(h)
                && v.len() < 200
            {
                v.push(line.to_string());
            }
        }
    }
    let mut commits = Vec::new();
    for record in log.split('\u{1e}') {
        let record = record.trim_start_matches('\n');
        if record.trim().is_empty() {
            continue;
        }
        let mut parts = record.splitn(4, '\u{1f}');
        let (Some(hash), Some(date), Some(subject)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let hash = hash.trim().to_string();
        let files = files_by_hash.remove(&hash).unwrap_or_default();
        commits.push(Commit {
            hash,
            date: date.trim().to_string(),
            subject: subject.trim().to_string(),
            body: parts.next().unwrap_or("").trim().to_string(),
            files,
        });
    }
    commits
}

pub fn semantic_time_machine(
    root: &Path,
    input: &str,
    active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let query = input.trim();
    if query.is_empty() {
        return vec![
            ("Semantic time machine — describe what you're looking for".into(),
             "Type words from a feature, bug or file (e.g. `auth token refresh`); commits are ranked by subject/body/changed-file overlap + recency.".into()),
            ("Tip".into(),
             format!("Searches the last {MAX_COMMITS} commits; open a result with the `git show <hash>` hint on its row.")),
        ];
    }
    let commits = parse_commits(root);
    if commits.is_empty() {
        return vec![
            ("No git history found".into(),
             "This folder is not a git repository (or has no commits / git is unavailable). Run `git init` and commit, then retry.".into()),
            ("Query".into(), query.to_string()),
        ];
    }
    let tokens = tokenize(query);
    let phrase = query.to_ascii_lowercase();
    let active_rel = active.map(|(p, _)| rel(root, p));
    let mut ranked: Vec<(f64, usize, &Commit)> = commits
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut s = score_commit(&tokens, &phrase, &c.subject, &c.body, &c.files, i);
            if s > 0.0
                && let Some(a) = &active_rel
                && c.files.iter().any(|f| f == a)
            {
                s += 2.0; // active-file commits are likelier relevant
            }
            (s, i, c)
        })
        .filter(|(s, _, _)| *s > 0.0)
        .collect();
    ranked.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });
    if ranked.is_empty() {
        return vec![(
            format!("No commits match `{query}`"),
            format!(
                "Searched {} commits. Try fewer/different words, a file name, or an error string.",
                commits.len()
            ),
        )];
    }
    let mut rows = vec![(
        format!("{} matching commit(s) for `{query}`", ranked.len()),
        format!(
            "Ranked from {} commits by subject/body/file overlap + recency{}",
            commits.len(),
            active_rel
                .as_ref()
                .map(|a| format!("; commits touching {a} boosted"))
                .unwrap_or_default()
        ),
    )];
    for (rank, (score, _, c)) in ranked.iter().take(30).enumerate() {
        let short: String = c.hash.chars().take(10).collect();
        let files_hint = if c.files.is_empty() {
            "no files listed".to_string()
        } else {
            format!(
                "{} file(s): {}",
                c.files.len(),
                truncate(&c.files.join(", "), 90)
            )
        };
        rows.push((
            format!(
                "#{} {} {} {} (score {:.1})",
                rank + 1,
                short,
                c.date,
                truncate(&c.subject, 80),
                score
            ),
            format!(
                "{files_hint} · inspect: git show {} · stat: git show --stat {}",
                c.hash, short
            ),
        ));
    }
    rows
}

// ---------------------------------------------------------------------------
// 5. Living specification
// ---------------------------------------------------------------------------

/// `pub fn` / `pub async fn` / `export function` signatures: (name, signature).
fn extract_pub_fns(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        let rest = t
            .strip_prefix("pub async fn ")
            .or_else(|| t.strip_prefix("pub fn "))
            .or_else(|| t.strip_prefix("pub(crate) fn "))
            .or_else(|| t.strip_prefix("export async function "))
            .or_else(|| t.strip_prefix("export function "));
        if let Some(rest) = rest {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() {
                out.push((name, truncate(t.trim_end_matches('{').trim(), 120)));
            }
        }
    }
    out
}

/// Test names as contracts: Rust `fn test_*` / `#[test]` fns, Python
/// `def test_*`, JS/TS `it("…")` / `test("…")`.
fn extract_test_names(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut pending_test_attr = false;
    for line in text.lines() {
        let t = line.trim();
        if t.contains("#[test") || t.contains("#[tokio::test") {
            pending_test_attr = true;
            // Fall through: `#[test] fn name()` may share the line.
            if !t.contains("fn ") {
                continue;
            }
        }
        if pending_test_attr && let Some(pos) = t.rfind("fn ") {
            let name: String = t[pos + 3..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() {
                out.push(name);
                pending_test_attr = false;
                continue;
            }
        }
        let rust_fn = t
            .strip_prefix("fn ")
            .or_else(|| t.strip_prefix("async fn "))
            .or_else(|| t.strip_prefix("pub fn "));
        if let Some(rest) = rust_fn {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if (pending_test_attr || name.starts_with("test_")) && !name.is_empty() {
                out.push(name);
            }
            pending_test_attr = false;
            continue;
        }
        if let Some(rest) = t.strip_prefix("def test_") {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            out.push(format!("test_{name}"));
            continue;
        }
        for prefix in ["it(\"", "it('", "test(\"", "test('"] {
            if let Some(rest) = t.strip_prefix(prefix) {
                let quote = prefix.chars().last().unwrap();
                if let Some(end) = rest.find(quote) {
                    out.push(rest[..end].to_string());
                }
            }
        }
    }
    out
}

/// Assertion lines (invariants the code itself enforces).
fn extract_asserts(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.contains("assert!")
            || t.contains("assert_eq!")
            || t.contains("assert_ne!")
            || t.contains("debug_assert")
            || t.starts_with("assert ")
            || t.starts_with("assert(")
            || t.contains("panic!(") && t.contains("if ")
        {
            out.push(truncate(t.trim_end_matches(';'), 120));
        }
    }
    out
}

fn is_tested(fn_name: &str, test_corpus_lower: &str, test_names: &[String]) -> bool {
    test_names.iter().any(|n| n.contains(fn_name)) || test_corpus_lower.contains(fn_name)
}

pub fn living_specification(
    root: &Path,
    input: &str,
    active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let files = walk_files(root, CODE_EXTS, 800);
    if files.is_empty() {
        return vec![(
            "Living specification — no source files found".into(),
            "No code files under this root (bounded scan skips target/.git/node_modules).".into(),
        )];
    }
    let filter_tokens = tokenize(input);
    let matches_filter = |s: &str| {
        filter_tokens.is_empty()
            || filter_tokens
                .iter()
                .any(|t| s.to_ascii_lowercase().contains(t.as_str()))
    };

    let mut invariants: Vec<(String, String)> = Vec::new(); // (file, text)
    let mut contracts: Vec<(String, String)> = Vec::new(); // (file, test name)
    let mut pub_fns: Vec<(String, String, String)> = Vec::new(); // (file, name, sig)
    let mut todos: Vec<(String, usize, String)> = Vec::new();
    let mut test_corpus = String::new();
    let mut all_test_names: Vec<String> = Vec::new();
    let mut fallible = 0usize;
    let mut optional = 0usize;

    for path in &files {
        let Some(text) = read_text(path) else {
            continue;
        };
        let file = rel(root, path);
        let is_test_file = file.contains("test") || file.contains("spec");
        for a in extract_asserts(&text) {
            invariants.push((file.clone(), a));
        }
        for name in extract_test_names(&text) {
            contracts.push((file.clone(), name.clone()));
            all_test_names.push(name);
        }
        if (is_test_file || text.contains("#[cfg(test)]")) && test_corpus.len() < 1_000_000 {
            test_corpus.push_str(&text.to_ascii_lowercase());
            test_corpus.push('\n');
        }
        for (name, sig) in extract_pub_fns(&text) {
            if sig.contains("-> Result") || sig.contains("Result<") {
                fallible += 1;
            }
            if sig.contains("-> Option") || sig.contains("Option<") {
                optional += 1;
            }
            pub_fns.push((file.clone(), name, sig));
        }
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if (t.contains("TODO") || t.contains("FIXME") || t.contains("HACK"))
                && todos.len() < 500
            {
                todos.push((file.clone(), i + 1, truncate(t, 110)));
            }
        }
    }

    // Drift: public fns with no test mentioning them.
    let untested: Vec<&(String, String, String)> = pub_fns
        .iter()
        .filter(|(_, name, _)| !is_tested(name, &test_corpus, &all_test_names))
        .collect();
    // Drift: assertions removed in the working-tree diff.
    let mut removed_asserts: Vec<String> = Vec::new();
    if let Some(diff) = git(root, &["diff", "HEAD", "--unified=0"]) {
        for line in diff.lines() {
            if line.starts_with('-') && !line.starts_with("---") {
                let body = line[1..].trim();
                if body.starts_with("assert") || body.starts_with("debug_assert") {
                    removed_asserts.push(truncate(body, 110));
                    if removed_asserts.len() >= 50 {
                        break;
                    }
                }
            }
        }
    }

    // Write the spec document (only sanctioned write besides other reports).
    let mut md = String::from(
        "# Living specification\n\nGenerated by term-ed ludicrous_repo. Invariants are inferred from assertions, test names and public signatures — review before treating as ground truth.\n\n",
    );
    md.push_str(&format!("## Summary\n\n- Source files scanned: {}\n- Assertions (invariants): {}\n- Test contracts: {}\n- Public functions: {} ({} fallible `Result`, {} optional `Option`)\n- Public functions without a mentioning test: {}\n- TODO/FIXME/HACK markers: {}\n- Assertions removed in working-tree diff: {}\n\n",
        files.len(), invariants.len(), contracts.len(), pub_fns.len(), fallible, optional, untested.len(), todos.len(), removed_asserts.len()));
    md.push_str("## Invariants (assertions)\n\n");
    for (f, a) in invariants.iter().take(1000) {
        md.push_str(&format!("- `{f}` — `{a}`\n"));
    }
    md.push_str("\n## Contracts (tests)\n\n");
    for (f, n) in contracts.iter().take(1000) {
        md.push_str(&format!("- `{f}` — {n}\n"));
    }
    md.push_str("\n## Public API\n\n");
    for (f, _, sig) in pub_fns.iter().take(1000) {
        md.push_str(&format!("- `{f}` — `{sig}`\n"));
    }
    md.push_str("\n## Drift / violations\n\n");
    for (f, name, _) in untested.iter().take(500) {
        md.push_str(&format!("- Untested public fn `{name}` in `{f}`\n"));
    }
    for a in &removed_asserts {
        md.push_str(&format!("- Assertion removed in diff: `{a}`\n"));
    }
    for (f, line, t) in todos.iter().take(500) {
        md.push_str(&format!("- `{f}:{line}` {t}\n"));
    }
    let report = write_report(root, "living-spec.md", &md);

    let active_rel = active.map(|(p, _)| rel(root, p));
    let mut rows = vec![(
        format!(
            "Living spec: {} invariant(s), {} contract(s), {} public fn(s)",
            invariants.len(),
            contracts.len(),
            pub_fns.len()
        ),
        format!(
            "{} files scanned · {} fallible (Result) · {} optional (Option){}",
            files.len(),
            fallible,
            optional,
            report
                .as_ref()
                .map(|p| format!(" · spec written to {}", rel(root, p)))
                .unwrap_or_default()
        ),
    )];
    if let Some(a) = &active_rel {
        let n_inv = invariants.iter().filter(|(f, _)| f == a).count();
        let n_pub = pub_fns.iter().filter(|(f, _, _)| f == a).count();
        rows.push((
            format!("Active file {a}"),
            format!("{n_inv} assertion(s), {n_pub} public fn(s) in this file"),
        ));
    }
    // Violations first — they are the actionable part.
    for a in removed_asserts.iter().take(10) {
        rows.push((format!("⚠ Assertion removed in diff: {a}"), "An invariant was deleted without (yet) a replacement — confirm intentional or restore it.".into()));
    }
    for (f, name, _) in untested
        .iter()
        .filter(|(f, n, _)| matches_filter(&format!("{f} {n}")))
        .take(15)
    {
        rows.push((
            format!("⚠ Untested public fn `{name}`"),
            format!("{f} — no test name/body mentions it; add a contract test or make it private."),
        ));
    }
    for (f, line, t) in todos.iter().take(8) {
        rows.push((format!("TODO/FIXME {f}:{line}"), t.clone()));
    }
    for (f, a) in invariants
        .iter()
        .filter(|(f, a)| matches_filter(&format!("{f} {a}")))
        .take(15)
    {
        rows.push((format!("Invariant: {a}"), f.clone()));
    }
    for (f, n) in contracts
        .iter()
        .filter(|(f, n)| matches_filter(&format!("{f} {n}")))
        .take(10)
    {
        rows.push((format!("Contract: {n}"), f.clone()));
    }
    if rows.len() == 1 {
        rows.push((
            "No invariants/contracts matched".into(),
            "Add assertions/tests, or clear the filter input to see everything.".into(),
        ));
    }
    rows
}

// ---------------------------------------------------------------------------
// 10. Whole-repo refactor (preview only — never applies)
// ---------------------------------------------------------------------------

/// Parse `old -> new` or `old new`; both sides must be valid identifiers.
fn parse_refactor_input(input: &str) -> Option<(String, String)> {
    let input = input.trim();
    let (old, new) = if let Some((a, b)) = input.split_once("->") {
        (a.trim().to_string(), b.trim().to_string())
    } else {
        let mut it = input.split_whitespace();
        (it.next()?.to_string(), it.next()?.to_string())
    };
    if is_ident(&old) && is_ident(&new) && old != new {
        Some((old, new))
    } else {
        None
    }
}

/// Word-boundary occurrences: (1-based line, 1-based column, line text).
/// Boundary = neighbouring char is not `[A-Za-z0-9_$]`.
fn find_occurrences(text: &str, needle: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    if needle.is_empty() {
        return out;
    }
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$';
    for (idx, line) in text.lines().enumerate() {
        let mut start = 0usize;
        while let Some(pos) = line[start..].find(needle) {
            let at = start + pos;
            let before_ok = line[..at]
                .chars()
                .last()
                .map(|c| !is_word(c))
                .unwrap_or(true);
            let after_ok = line[at + needle.len()..]
                .chars()
                .next()
                .map(|c| !is_word(c))
                .unwrap_or(true);
            if before_ok && after_ok {
                out.push((idx + 1, line[..at].chars().count() + 1, truncate(line, 140)));
            }
            start = at + needle.len();
            if out.len() >= 10_000 {
                return out;
            }
        }
    }
    out
}

pub fn whole_repo_refactor(
    root: &Path,
    input: &str,
    active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let Some((old, new)) = parse_refactor_input(input) else {
        return vec![
            ("Whole-repo refactor — usage".into(),
             "Enter `old_name -> new_name` (or `old_name new_name`). Both must be identifiers (letters/digits/_/$, ≥2 chars, not starting with a digit) and different.".into()),
            ("Preview only".into(),
             "This finds every word-boundary occurrence and writes a plan; it never edits source. You approve and apply.".into()),
        ];
    };
    let files = walk_files(root, TEXT_EXTS, MAX_FILES);
    let active_rel = active.map(|(p, _)| rel(root, p));
    type Occurrence = (usize, usize, String);
    let mut per_file: Vec<(String, Vec<Occurrence>)> = Vec::new();
    let mut total = 0usize;
    for path in &files {
        if total >= 10_000 {
            break;
        }
        let Some(text) = read_text(path) else {
            continue;
        };
        let occ = find_occurrences(&text, &old);
        if !occ.is_empty() {
            total += occ.len();
            per_file.push((rel(root, path), occ));
        }
    }
    per_file.sort_by(|a, b| {
        let a_active = active_rel.as_deref() == Some(a.0.as_str());
        let b_active = active_rel.as_deref() == Some(b.0.as_str());
        b_active
            .cmp(&a_active)
            .then(b.1.len().cmp(&a.1.len()))
            .then(a.0.cmp(&b.0))
    });

    // Refactor plan JSON (report write only; source untouched).
    let mut json = format!(
        "{{\n  \"old\": \"{}\",\n  \"new\": \"{}\",\n  \"total_occurrences\": {},\n  \"files_affected\": {},\n  \"applied\": false,\n  \"apply\": \"Review this plan, then apply with your editor/LSP rename-symbol, or: git grep -lw '{}' -- . | xargs sed -i 's/\\\\b{}\\\\b/{}/g'  (then review git diff and run tests; strings/comments are included in the preview)\",\n  \"files\": [",
        json_escape(&old),
        json_escape(&new),
        total,
        per_file.len(),
        json_escape(&old),
        json_escape(&old),
        json_escape(&new)
    );
    for (i, (file, occ)) in per_file.iter().enumerate() {
        let lines: Vec<String> = occ
            .iter()
            .map(|(l, c, _)| format!("{{\"line\":{l},\"column\":{c}}}"))
            .collect();
        json.push_str(&format!(
            "{}\n    {{\"path\": \"{}\", \"count\": {}, \"occurrences\": [{}]}}",
            if i == 0 { "" } else { "," },
            json_escape(file),
            occ.len(),
            lines.join(",")
        ));
    }
    json.push_str("\n  ]\n}\n");
    let report = write_report(root, "refactor-plan.json", &json);

    if total == 0 {
        return vec![(
            format!("No occurrences of `{old}` found"),
            format!(
                "Scanned {} text files (word-boundary match). Nothing to rename to `{new}`.",
                files.len()
            ),
        )];
    }
    let mut rows = vec![(
        format!(
            "Rename `{old}` → `{new}`: {total} occurrence(s) in {} file(s) — PREVIEW, nothing applied",
            per_file.len()
        ),
        format!(
            "Plan: {} · Apply path: review plan → LSP rename-symbol (safest) or the sed command in the plan → git diff → run tests. Strings/comments included.",
            report
                .as_ref()
                .map(|p| rel(root, p))
                .unwrap_or_else(|| "(plan write failed)".into())
        ),
    )];
    for (file, occ) in per_file.iter().take(50) {
        let samples: Vec<String> = occ
            .iter()
            .take(3)
            .map(|(l, _, t)| format!("L{l}: {t}"))
            .collect();
        rows.push((
            format!(
                "{file} — {} occurrence(s){}",
                occ.len(),
                if active_rel.as_deref() == Some(file.as_str()) {
                    " (active file)"
                } else {
                    ""
                }
            ),
            samples.join("  ·  "),
        ));
    }
    if per_file.len() > 50 {
        rows.push((
            format!("…and {} more file(s)", per_file.len() - 50),
            "Full list with line/column for every occurrence is in the refactor plan JSON.".into(),
        ));
    }
    rows
}

// ---------------------------------------------------------------------------
// 11. Bug oracle
// ---------------------------------------------------------------------------

const FIX_KEYWORDS: &[&str] = &[
    "fix",
    "bug",
    "hotfix",
    "revert",
    "crash",
    "regression",
    "patch",
    "broken",
    "error",
];

fn is_fix_subject(subject: &str) -> bool {
    let lower = subject.to_ascii_lowercase();
    FIX_KEYWORDS.iter().any(|k| lower.contains(k))
}

/// (lines, branch points). Branch points approximate cyclomatic complexity:
/// control-flow keywords, `&&`/`||`, `?` error propagation, unwrap/panic.
fn complexity(text: &str) -> (usize, usize) {
    let mut branches = 0usize;
    let mut lines = 0usize;
    for line in text.lines() {
        lines += 1;
        let t = line.trim_start();
        for kw in [
            "if ", "if(", "else if", "match ", "for ", "while ", "catch", "case ",
        ] {
            if t.starts_with(kw) || t.contains(&format!(" {kw}")) {
                branches += 1;
            }
        }
        branches += line.matches("&&").count()
            + line.matches("||").count()
            + line.matches(".unwrap()").count()
            + line.matches("panic!").count();
        if t.ends_with("?;") || t.contains(")?") {
            branches += 1;
        }
    }
    (lines, branches)
}

/// Risk = churn × complexity × past-fix history, each factor ≥1 so a file
/// with no history still ranks by complexity alone.
fn risk_score(churn: usize, fix_touches: usize, lines: usize, branches: usize) -> f64 {
    let churn_factor = 1.0 + (churn as f64).ln_1p();
    let complexity_factor = 1.0 + branches as f64 / 25.0 + lines as f64 / 400.0;
    let fix_factor = 1.0 + fix_touches as f64 * 0.75;
    churn_factor * complexity_factor * fix_factor
}

pub fn bug_oracle(
    root: &Path,
    input: &str,
    active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    // Churn + fix history from git (capped at 1000 commits).
    let mut churn: HashMap<String, usize> = HashMap::new();
    let mut fixes: HashMap<String, usize> = HashMap::new();
    let mut have_git = false;
    if let Some(log) = git(
        root,
        &["log", "-n1000", "--name-only", "--pretty=format:%H%x1f%s"],
    ) {
        have_git = true;
        let mut current_fix = false;
        for line in log.lines() {
            if let Some((hash, subject)) = line.split_once('\u{1f}')
                && hash.len() >= 7
                && hash.chars().all(|c| c.is_ascii_hexdigit())
            {
                current_fix = is_fix_subject(subject);
                continue;
            }
            let file = line.trim();
            if !file.is_empty() {
                *churn.entry(file.to_string()).or_insert(0) += 1;
                if current_fix {
                    *fixes.entry(file.to_string()).or_insert(0) += 1;
                }
            }
        }
    }

    let files = walk_files(root, CODE_EXTS, MAX_FILES);
    if files.is_empty() {
        return vec![(
            "Bug oracle — no source files found".into(),
            "No code files under this root (bounded scan skips target/.git/node_modules).".into(),
        )];
    }
    let filter = input.trim().to_ascii_lowercase();
    let mut scored: Vec<(f64, String, usize, usize, usize, usize)> = Vec::new();
    for path in &files {
        let file = rel(root, path);
        if !filter.is_empty() && !file.to_ascii_lowercase().contains(&filter) {
            continue;
        }
        let Some(text) = read_text(path) else {
            continue;
        };
        let (lines, branches) = complexity(&text);
        let c = churn.get(&file).copied().unwrap_or(0);
        let f = fixes.get(&file).copied().unwrap_or(0);
        scored.push((
            risk_score(c, f, lines, branches),
            file,
            c,
            f,
            lines,
            branches,
        ));
    }
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });

    let active_rel = active.map(|(p, _)| rel(root, p));
    let mut rows = vec![(
        format!(
            "Bug oracle heatmap — top {} of {} file(s)",
            scored.len().min(30),
            scored.len()
        ),
        if have_git {
            "Risk = churn (commits touching file, last 1000) × complexity (lines/branches) × past-fix commits. Highest first — review/test these before shipping.".into()
        } else {
            "No git history available — ranking by complexity only (churn/fix factors = 0).".into()
        },
    )];
    if let Some(a) = &active_rel
        && let Some(pos) = scored.iter().position(|s| &s.1 == a)
    {
        let s = &scored[pos];
        rows.push((
            format!("Active file {a}: risk rank #{} (risk {:.1})", pos + 1, s.0),
            format!(
                "churn {} · fix-commits {} · {} lines · {} branch points",
                s.2, s.3, s.4, s.5
            ),
        ));
    }
    for (rank, (risk, file, c, f, lines, branches)) in scored.iter().take(30).enumerate() {
        let heat = if *risk >= 20.0 {
            "🔥🔥"
        } else if *risk >= 10.0 {
            "🔥"
        } else if *risk >= 5.0 {
            "▲"
        } else {
            "·"
        };
        rows.push((
            format!("#{} {} {} — risk {:.1}", rank + 1, heat, file, risk),
            format!("churn {c} commit(s) · past-fix {f} · {lines} lines · {branches} branch points ({:.1}/100 lines)",
                if *lines > 0 { *branches as f64 * 100.0 / *lines as f64 } else { 0.0 }),
        ));
    }
    rows
}

// ---------------------------------------------------------------------------
// 16. Architecture cartographer
// ---------------------------------------------------------------------------

/// Raw import targets from one file, by language family.
fn extract_imports(text: &str, ext: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        match ext {
            "rs" => {
                let mod_decl = t
                    .strip_prefix("pub mod ")
                    .or_else(|| t.strip_prefix("pub(crate) mod "))
                    .or_else(|| t.strip_prefix("mod "))
                    .and_then(|r| r.strip_suffix(';'));
                if let Some(rest) = mod_decl {
                    let name = rest.trim();
                    if !name.is_empty()
                        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    {
                        out.push(format!("mod:{name}"));
                    }
                } else if let Some(rest) = t
                    .strip_prefix("use ")
                    .or_else(|| t.strip_prefix("pub use "))
                {
                    let path = rest.trim_end_matches(';').trim();
                    // crate::a::b / super::a / self::a / external::…
                    // Emit each lowercase (module-like) segment after the
                    // root: `crate::db::store` depends on both modules,
                    // while `crate::config::Config` stops at the type.
                    let mut parts = path.split("::");
                    if let Some(first) = parts.next()
                        && matches!(first, "crate" | "super" | "self")
                    {
                        for segment in parts.take(3) {
                            let name: String = segment
                                .chars()
                                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                                .collect();
                            if name
                                .chars()
                                .next()
                                .map(|c| c.is_ascii_lowercase() || c == '_')
                                .unwrap_or(false)
                            {
                                out.push(format!("mod:{name}"));
                            } else {
                                break;
                            }
                        }
                    }
                }
            }
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => {
                for marker in [
                    "from \"",
                    "from '",
                    "require(\"",
                    "require('",
                    "import(\"",
                    "import('",
                ] {
                    if let Some(pos) = t.find(marker) {
                        let rest = &t[pos + marker.len()..];
                        let quote = marker.chars().last().unwrap();
                        if let Some(end) = rest.find(quote) {
                            let spec = &rest[..end];
                            if spec.starts_with('.') {
                                out.push(format!("rel:{spec}"));
                            }
                        }
                    }
                }
            }
            "py" => {
                if let Some(rest) = t.strip_prefix("from ") {
                    if let Some(module) = rest.split_whitespace().next() {
                        out.push(format!("py:{module}"));
                    }
                } else if let Some(rest) = t.strip_prefix("import ") {
                    for part in rest.split(',') {
                        if let Some(module) = part.split_whitespace().next() {
                            out.push(format!("py:{module}"));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Layer classification by path naming (heuristic, deliberately coarse).
fn layer_of(path: &str) -> Option<&'static str> {
    let p = path.to_ascii_lowercase();
    let has = |words: &[&str]| {
        words.iter().any(|w| {
            p.split('/').any(|seg| {
                seg == *w || seg.starts_with(&format!("{w}_")) || seg.starts_with(&format!("{w}."))
            })
        })
    };
    if has(&[
        "ui",
        "view",
        "views",
        "component",
        "components",
        "frontend",
        "pages",
        "screen",
        "screens",
        "widget",
        "widgets",
    ]) {
        Some("ui")
    } else if has(&[
        "db",
        "database",
        "data",
        "repository",
        "repositories",
        "storage",
        "persistence",
        "sql",
        "models",
        "model",
    ]) {
        Some("db")
    } else if has(&["domain", "core", "logic", "engine"]) {
        Some("domain")
    } else if has(&[
        "service",
        "services",
        "app",
        "api",
        "server",
        "handler",
        "handlers",
        "controller",
        "controllers",
    ]) {
        Some("service")
    } else {
        None
    }
}

/// ui→db skips the service/domain layers; db/domain reaching up into
/// ui/service inverts the dependency direction.
fn is_layer_violation(from: &str, to: &str) -> bool {
    matches!(
        (from, to),
        ("ui", "db") | ("db", "ui") | ("db", "service") | ("domain", "ui") | ("domain", "db")
    )
}

/// Cycle detection via DFS colouring; each cycle returned once, canonically
/// rotated, capped at 20.
fn find_cycles(graph: &BTreeMap<String, Vec<String>>) -> Vec<Vec<String>> {
    #[derive(Clone, Copy, PartialEq)]
    enum Color {
        White,
        Gray,
        Black,
    }
    let mut color: HashMap<&str, Color> =
        graph.keys().map(|k| (k.as_str(), Color::White)).collect();
    let mut cycles: Vec<Vec<String>> = Vec::new();
    let mut seen: BTreeSet<Vec<String>> = BTreeSet::new();

    fn dfs<'a>(
        node: &'a str,
        graph: &'a BTreeMap<String, Vec<String>>,
        color: &mut HashMap<&'a str, Color>,
        stack: &mut Vec<&'a str>,
        cycles: &mut Vec<Vec<String>>,
        seen: &mut BTreeSet<Vec<String>>,
    ) {
        color.insert(node, Color::Gray);
        stack.push(node);
        if let Some(neighbours) = graph.get(node) {
            for next in neighbours {
                if cycles.len() >= 20 {
                    break;
                }
                match color.get(next.as_str()).copied().unwrap_or(Color::Black) {
                    Color::Gray => {
                        if let Some(pos) = stack.iter().position(|n| *n == next.as_str()) {
                            let mut cycle: Vec<String> =
                                stack[pos..].iter().map(|s| s.to_string()).collect();
                            // Canonical rotation for dedupe.
                            if let Some(min_pos) = cycle
                                .iter()
                                .enumerate()
                                .min_by(|a, b| a.1.cmp(b.1))
                                .map(|(i, _)| i)
                            {
                                cycle.rotate_left(min_pos);
                            }
                            if seen.insert(cycle.clone()) {
                                cycles.push(cycle);
                            }
                        }
                    }
                    Color::White => dfs(next, graph, color, stack, cycles, seen),
                    Color::Black => {}
                }
            }
        }
        stack.pop();
        color.insert(node, Color::Black);
    }

    for node in graph.keys() {
        if color.get(node.as_str()) == Some(&Color::White) && cycles.len() < 20 {
            let mut stack = Vec::new();
            dfs(node, graph, &mut color, &mut stack, &mut cycles, &mut seen);
        }
    }
    cycles
}

/// Transitive reverse dependents of `target` with BFS depth (blast radius).
fn reverse_dependents(graph: &BTreeMap<String, Vec<String>>, target: &str) -> Vec<(String, usize)> {
    let mut reverse: HashMap<&str, Vec<&str>> = HashMap::new();
    for (from, tos) in graph {
        for to in tos {
            reverse.entry(to.as_str()).or_default().push(from.as_str());
        }
    }
    let mut visited: HashMap<String, usize> = HashMap::new();
    let mut queue: VecDeque<(String, usize)> = VecDeque::new();
    queue.push_back((target.to_string(), 0));
    visited.insert(target.to_string(), 0);
    let mut out = Vec::new();
    while let Some((node, depth)) = queue.pop_front() {
        if let Some(dependents) = reverse.get(node.as_str()) {
            for dep in dependents {
                if !visited.contains_key(*dep) {
                    visited.insert(dep.to_string(), depth + 1);
                    out.push((dep.to_string(), depth + 1));
                    queue.push_back((dep.to_string(), depth + 1));
                }
            }
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
    out
}

pub fn architecture_cartographer(
    root: &Path,
    input: &str,
    active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let files = walk_files(root, CODE_EXTS, MAX_FILES);
    if files.is_empty() {
        return vec![(
            "Architecture cartographer — no source files found".into(),
            "No code files under this root (bounded scan skips target/.git/node_modules).".into(),
        )];
    }
    // Node set + resolution indexes.
    let nodes: Vec<String> = files.iter().map(|p| rel(root, p)).collect();
    let node_set: BTreeSet<&str> = nodes.iter().map(|n| n.as_str()).collect();
    let mut by_stem: HashMap<String, Vec<String>> = HashMap::new();
    for node in &nodes {
        let stem = Path::new(node)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        by_stem.entry(stem).or_default().push(node.clone());
    }

    let resolve = |from: &str, raw: &str| -> Option<String> {
        let (kind, target) = raw.split_once(':')?;
        match kind {
            "mod" => {
                // Prefer a sibling file, then <name>/mod.rs, then unique stem.
                let dir = Path::new(from)
                    .parent()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                for cand in [
                    format!("{dir}/{target}.rs"),
                    format!("{dir}/{target}/mod.rs"),
                    format!("{target}.rs"),
                    format!("src/{target}.rs"),
                    format!("src/{target}/mod.rs"),
                ] {
                    let cand = cand.trim_start_matches('/').to_string();
                    if node_set.contains(cand.as_str()) {
                        return Some(cand);
                    }
                }
                match by_stem.get(target).map(|v| v.as_slice()) {
                    Some([only]) => Some(only.clone()),
                    _ => None,
                }
            }
            "rel" => {
                // Normalise ./ ../ against the importing file's directory.
                let mut parts: Vec<&str> = Path::new(from)
                    .parent()
                    .map(|p| p.to_str().unwrap_or(""))
                    .unwrap_or("")
                    .split('/')
                    .filter(|s| !s.is_empty())
                    .collect();
                for seg in target.split('/') {
                    match seg {
                        "." | "" => {}
                        ".." => {
                            parts.pop();
                        }
                        s => parts.push(s),
                    }
                }
                let base = parts.join("/");
                for cand in [
                    base.clone(),
                    format!("{base}.ts"),
                    format!("{base}.tsx"),
                    format!("{base}.js"),
                    format!("{base}.jsx"),
                    format!("{base}.mjs"),
                    format!("{base}/index.ts"),
                    format!("{base}/index.js"),
                ] {
                    if node_set.contains(cand.as_str()) {
                        return Some(cand);
                    }
                }
                None
            }
            "py" => {
                let name = target
                    .trim_start_matches('.')
                    .split('.')
                    .next()
                    .unwrap_or("");
                if name.is_empty() {
                    return None;
                }
                match by_stem.get(name).map(|v| v.as_slice()) {
                    Some([only]) => Some(only.clone()),
                    _ => None,
                }
            }
            _ => None,
        }
    };

    let mut graph: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut edge_count = 0usize;
    for (path, node) in files.iter().zip(nodes.iter()) {
        let mut deps = BTreeSet::new();
        if let Some(text) = read_text(path) {
            for raw in extract_imports(&text, &ext_of(path)) {
                if let Some(to) = resolve(node, &raw)
                    && &to != node
                {
                    deps.insert(to);
                }
            }
        }
        edge_count += deps.len();
        graph.insert(node.clone(), deps.into_iter().collect());
    }

    let cycles = find_cycles(&graph);
    let mut violations: Vec<(String, String, &'static str, &'static str)> = Vec::new();
    let mut indegree: HashMap<&str, usize> = HashMap::new();
    for (from, tos) in &graph {
        for to in tos {
            *indegree.entry(to.as_str()).or_insert(0) += 1;
            if let (Some(fl), Some(tl)) = (layer_of(from), layer_of(to))
                && is_layer_violation(fl, tl)
            {
                violations.push((from.clone(), to.clone(), fl, tl));
            }
        }
    }
    let mut hubs: Vec<(&str, usize)> = indegree.into_iter().collect();
    hubs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));

    // Reports: graph JSON + Graphviz DOT.
    let mut json = String::from("{\n  \"nodes\": [");
    json.push_str(
        &nodes
            .iter()
            .map(|n| format!("\"{}\"", json_escape(n)))
            .collect::<Vec<_>>()
            .join(", "),
    );
    json.push_str("],\n  \"edges\": [");
    let mut first = true;
    for (from, tos) in &graph {
        for to in tos {
            json.push_str(&format!(
                "{}\n    {{\"from\": \"{}\", \"to\": \"{}\"}}",
                if first { "" } else { "," },
                json_escape(from),
                json_escape(to)
            ));
            first = false;
        }
    }
    json.push_str("\n  ],\n  \"cycles\": [");
    json.push_str(
        &cycles
            .iter()
            .map(|c| {
                format!(
                    "[{}]",
                    c.iter()
                        .map(|n| format!("\"{}\"", json_escape(n)))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join(", "),
    );
    json.push_str("]\n}\n");
    let json_report = write_report(root, "architecture.json", &json);
    let mut dot = String::from("digraph architecture {\n  rankdir=LR;\n");
    for (from, tos) in &graph {
        for to in tos {
            dot.push_str(&format!(
                "  \"{}\" -> \"{}\";\n",
                json_escape(from),
                json_escape(to)
            ));
        }
    }
    dot.push_str("}\n");
    let dot_report = write_report(root, "architecture.dot", &dot);

    let mut rows = vec![(
        format!(
            "Architecture: {} module(s), {} dependency edge(s), {} cycle(s), {} layering violation(s)",
            graph.len(),
            edge_count,
            cycles.len(),
            violations.len()
        ),
        format!(
            "Graph: {} · DOT: {} (render with `dot -Tsvg`)",
            json_report
                .as_ref()
                .map(|p| rel(root, p))
                .unwrap_or_else(|| "(write failed)".into()),
            dot_report
                .as_ref()
                .map(|p| rel(root, p))
                .unwrap_or_else(|| "(write failed)".into())
        ),
    )];
    for (hub, n) in hubs.iter().take(5) {
        if *n > 0 {
            rows.push((
                format!("Hub: {hub}"),
                format!("{n} module(s) depend on it — changes here have the widest blast radius."),
            ));
        }
    }
    for cycle in cycles.iter().take(10) {
        rows.push((
            format!("⚠ Cycle: {}", cycle.join(" → ")),
            "Circular dependency — break it by extracting the shared piece or inverting one edge."
                .into(),
        ));
    }
    for (from, to, fl, tl) in violations.iter().take(10) {
        rows.push((
            format!("⚠ Layering: {from} ({fl}) → {to} ({tl})"),
            "Dependency skips/inverts layers (heuristic by path name) — route it through the service/domain layer.".into(),
        ));
    }

    // Blast radius for the requested module/file (or the active file).
    let query = input.trim();
    let target_query: Option<String> = if !query.is_empty() {
        Some(query.to_string())
    } else {
        active.map(|(p, _)| rel(root, p))
    };
    match target_query {
        Some(q) => {
            let q_lower = q.to_ascii_lowercase();
            let target = nodes
                .iter()
                .find(|n| n.as_str() == q)
                .or_else(|| {
                    nodes.iter().find(|n| {
                        Path::new(n)
                            .file_stem()
                            .map(|s| s.to_string_lossy().eq_ignore_ascii_case(&q))
                            .unwrap_or(false)
                    })
                })
                .or_else(|| {
                    nodes
                        .iter()
                        .find(|n| n.to_ascii_lowercase().contains(&q_lower))
                });
            match target {
                Some(target) => {
                    let blast = reverse_dependents(&graph, target);
                    rows.push((
                        format!(
                            "Blast radius of {target}: {} transitive dependent(s)",
                            blast.len()
                        ),
                        if blast.is_empty() {
                            "Nothing depends on it — safe to change/remove in isolation.".into()
                        } else {
                            "Changing it can affect every module below (depth = hops away).".into()
                        },
                    ));
                    for (dep, depth) in blast.iter().take(30) {
                        rows.push((
                            format!("  depth {depth}: {dep}"),
                            format!("depends (transitively) on {target}"),
                        ));
                    }
                }
                None => rows.push((
                    format!("No module matches `{q}`"),
                    "Enter a file path or module name from this repo to see its blast radius."
                        .into(),
                )),
            }
        }
        None => rows.push((
            "Blast radius".into(),
            "Enter a module/file name to see everything that transitively depends on it.".into(),
        )),
    }
    rows
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_scoring_weights_subject_over_body_and_rewards_recency() {
        let tokens = tokenize("auth token refresh");
        let files = vec!["src/auth.rs".to_string()];
        let subject_hit = score_commit(
            &tokens,
            "auth token refresh",
            "auth token refresh fix",
            "",
            &[],
            0,
        );
        let body_hit = score_commit(
            &tokens,
            "auth token refresh",
            "misc",
            "auth token refresh",
            &[],
            0,
        );
        let file_hit = score_commit(&tokens, "zzz", "misc", "", &files, 0);
        let no_hit = score_commit(
            &tokens,
            "auth token refresh",
            "unrelated",
            "nothing",
            &[],
            0,
        );
        assert!(subject_hit > body_hit, "{subject_hit} vs {body_hit}");
        assert!(file_hit > 0.0);
        assert_eq!(no_hit, 0.0);
        let newer = score_commit(&tokens, "zzz", "auth", "", &[], 0);
        let older = score_commit(&tokens, "zzz", "auth", "", &[], 500);
        assert!(newer > older);
    }

    #[test]
    fn invariant_and_contract_extraction() {
        let src = "pub fn parse(input: &str) -> Result<Config, Error> { assert!(!input.is_empty()); todo!() }\n\
                   pub async fn load() -> Option<String> { None }\n\
                   fn helper() { debug_assert!(true); }\n\
                   #[test]\nfn parse_rejects_empty() {}\n\
                   fn test_round_trip() {}\n";
        let pubs = extract_pub_fns(src);
        assert_eq!(pubs.len(), 2);
        assert_eq!(pubs[0].0, "parse");
        assert!(pubs[0].1.contains("Result"));
        let tests = extract_test_names(src);
        assert!(tests.contains(&"parse_rejects_empty".to_string()));
        assert!(tests.contains(&"test_round_trip".to_string()));
        let asserts = extract_asserts(src);
        assert_eq!(asserts.len(), 2);
        assert!(is_tested("parse", "", &tests)); // parse_rejects_empty mentions it
        assert!(!is_tested("load", "", &tests));
        let py = extract_test_names("def test_login():\n    assert True\n");
        assert_eq!(py, vec!["test_login".to_string()]);
        let js = extract_test_names("it(\"renders header\", () => {});\n");
        assert_eq!(js, vec!["renders header".to_string()]);
    }

    #[test]
    fn occurrence_finding_respects_word_boundaries() {
        let text = "let count = count_items + recount;\ncount += 1; // count\n";
        let occ = find_occurrences(text, "count");
        // Line 1: only the standalone `count` (not count_items/recount).
        // Line 2: both occurrences.
        assert_eq!(occ.len(), 3);
        assert_eq!(occ[0].0, 1);
        assert_eq!(occ[1].0, 2);
        assert_eq!(
            parse_refactor_input("old_name -> new_name"),
            Some(("old_name".into(), "new_name".into()))
        );
        assert_eq!(
            parse_refactor_input("old_name new_name"),
            Some(("old_name".into(), "new_name".into()))
        );
        assert!(parse_refactor_input("9bad -> new_name").is_none());
        assert!(parse_refactor_input("same -> same").is_none());
        assert!(parse_refactor_input("only_one").is_none());
    }

    #[test]
    fn risk_ranking_is_monotonic_in_each_factor() {
        let base = risk_score(0, 0, 100, 10);
        assert!(risk_score(50, 0, 100, 10) > base, "churn raises risk");
        assert!(risk_score(0, 5, 100, 10) > base, "past fixes raise risk");
        assert!(risk_score(0, 0, 2000, 200) > base, "complexity raises risk");
        assert!(is_fix_subject("fix crash in parser"));
        assert!(is_fix_subject("Hotfix: regression"));
        assert!(!is_fix_subject("add feature"));
        let (lines, branches) = complexity("fn f() {\n if a && b { g()?; }\n x.unwrap();\n}\n");
        assert_eq!(lines, 4);
        assert!(branches >= 3, "branches={branches}");
    }

    #[test]
    fn cycle_detection_and_blast_radius() {
        let mut graph: BTreeMap<String, Vec<String>> = BTreeMap::new();
        graph.insert("a.rs".into(), vec!["b.rs".into()]);
        graph.insert("b.rs".into(), vec!["c.rs".into()]);
        graph.insert("c.rs".into(), vec!["a.rs".into()]); // a→b→c→a
        graph.insert("d.rs".into(), vec!["a.rs".into()]);
        graph.insert("e.rs".into(), vec![]);
        let cycles = find_cycles(&graph);
        assert_eq!(cycles.len(), 1);
        assert_eq!(cycles[0].len(), 3);
        let blast = reverse_dependents(&graph, "c.rs");
        let names: Vec<&str> = blast.iter().map(|(n, _)| n.as_str()).collect();
        assert!(names.contains(&"b.rs") && names.contains(&"a.rs") && names.contains(&"d.rs"));
        assert!(!names.contains(&"e.rs"));
        // Acyclic graph: no cycles.
        let mut dag: BTreeMap<String, Vec<String>> = BTreeMap::new();
        dag.insert("x".into(), vec!["y".into()]);
        dag.insert("y".into(), vec![]);
        assert!(find_cycles(&dag).is_empty());
    }

    #[test]
    fn import_extraction_and_layering() {
        let rs = "mod parser;\nuse crate::config::Config;\nuse std::collections::HashMap;\n";
        let imports = extract_imports(rs, "rs");
        assert!(imports.contains(&"mod:parser".to_string()));
        assert!(imports.contains(&"mod:config".to_string()));
        assert_eq!(imports.len(), 2, "std:: must not become a local edge");
        let ts = "import { x } from './util';\nimport React from 'react';\n";
        assert_eq!(extract_imports(ts, "ts"), vec!["rel:./util".to_string()]);
        let py = "from app.db import conn\nimport os\n";
        let py_imports = extract_imports(py, "py");
        assert!(py_imports.contains(&"py:app.db".to_string()));
        assert_eq!(layer_of("src/ui/home.rs"), Some("ui"));
        assert_eq!(layer_of("src/db/store.rs"), Some("db"));
        assert!(is_layer_violation("ui", "db"));
        assert!(is_layer_violation("domain", "ui"));
        assert!(!is_layer_violation("ui", "service"));
        assert!(!is_layer_violation("service", "db"));
    }

    #[test]
    fn empty_inputs_give_instructions_not_panics() {
        let root = Path::new("/nonexistent-ludicrous-root");
        assert!(!semantic_time_machine(root, "", None).is_empty());
        assert!(!semantic_time_machine(root, "anything", None).is_empty());
        assert!(!whole_repo_refactor(root, "", None).is_empty());
        assert!(!living_specification(root, "", None).is_empty());
        assert!(!bug_oracle(root, "", None).is_empty());
        assert!(!architecture_cartographer(root, "", None).is_empty());
    }
}
