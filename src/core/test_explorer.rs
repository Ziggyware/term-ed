//! Test explorer: discover, run, and report tests across the workspace's
//! frameworks from one shared core, so the TUI and the desktop surface show
//! the same test tree, run the same commands, and parse results identically.
//!
//! Supported frameworks: Cargo (Rust `#[test]`), pytest (Python
//! `def test_*`), Jest (JS/TS `test('...')` / `it('...')`), and Go
//! (`func TestXxx`). Discovery is line-oriented and dependency-free — no
//! subprocesses are spawned here; this module only *describes* the argv to
//! run and *parses* captured output, leaving process management (and its
//! permission prompts) to the surfaces' existing task runner.
//!
//! Guarantees:
//! - std only; bounded scanning (same caps as the workspace index).
//! - Deterministic: discovery results are sorted by (path, line) and
//!   de-duplicated; failure lists preserve first-seen order.
//! - Honest parsing: unrecognized output yields zero counts, never guesses.

use std::path::Path;

/// Hard cap on files scanned in one discovery pass.
pub const MAX_FILES: usize = 20_000;

/// Files larger than this are skipped (generated bundles, fixtures dumps).
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// One discovered test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestCase {
    /// Test name as the framework knows it (function name for
    /// cargo/pytest/go, the title string for jest).
    pub name: String,
    /// Root-relative path of the file declaring the test.
    pub path: String,
    /// 0-based line number of the declaration.
    pub line: usize,
    /// One of "cargo", "pytest", "jest", "go".
    pub framework: String,
}

/// Parsed result of a test run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TestRunSummary {
    pub passed: usize,
    pub failed: usize,
    pub ignored: usize,
    /// Names of failing tests, first-seen order, de-duplicated.
    pub failures: Vec<String>,
}

impl TestRunSummary {
    /// One-line human summary, e.g. "42 passed, 1 failed, 2 ignored —
    /// failures: tests::flaky". The failure list is capped for display;
    /// `failures` itself always holds every name.
    pub fn summary(&self) -> String {
        let mut out = format!(
            "{} passed, {} failed, {} ignored",
            self.passed, self.failed, self.ignored
        );
        if !self.failures.is_empty() {
            let shown: Vec<&str> = self.failures.iter().take(5).map(String::as_str).collect();
            out.push_str(" — failures: ");
            out.push_str(&shown.join(", "));
            if self.failures.len() > shown.len() {
                out.push_str(&format!(", +{} more", self.failures.len() - shown.len()));
            }
        }
        out
    }

    fn record_failure(&mut self, name: &str) {
        let name = name.trim();
        if !name.is_empty() && !self.failures.iter().any(|f| f == name) {
            self.failures.push(name.to_string());
        }
    }
}

// ---------------------------------------------------------------------------
// Discovery
// ---------------------------------------------------------------------------

/// Discover tests in one file's text. The framework is chosen by file
/// extension; unknown extensions yield no tests.
pub fn discover_in_text(path: &str, text: &str) -> Vec<TestCase> {
    match extension_of(path).as_str() {
        "rs" => discover_rust(path, text),
        "py" => discover_python(path, text),
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" => discover_jest(path, text),
        "go" => discover_go(path, text),
        _ => Vec::new(),
    }
}

/// Discover tests across `files` (root-relative) under `root`, applying the
/// same caps as the workspace index: at most [`MAX_FILES`] files, skip
/// oversized / binary-looking / unreadable files without failing the pass.
pub fn discover(root: &Path, files: &[String]) -> Vec<TestCase> {
    let mut tests = Vec::new();
    for rel in files.iter().take(MAX_FILES) {
        let full = root.join(rel);
        match std::fs::metadata(&full) {
            Ok(meta) if meta.is_file() && meta.len() <= MAX_FILE_BYTES => {}
            _ => continue,
        }
        let bytes = match std::fs::read(&full) {
            Ok(bytes) if (bytes.len() as u64) <= MAX_FILE_BYTES => bytes,
            _ => continue,
        };
        if bytes.iter().take(8192).any(|&b| b == 0) {
            continue; // binary-looking
        }
        let text = String::from_utf8_lossy(&bytes);
        tests.extend(discover_in_text(rel, &text));
    }
    tests.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then_with(|| a.line.cmp(&b.line))
            .then_with(|| a.name.cmp(&b.name))
    });
    tests.dedup_by(|a, b| a.path == b.path && a.line == b.line && a.name == b.name);
    tests
}

/// Rust: `#[test]` / `#[tokio::test]` (with or without arguments) followed
/// by a `fn name`. Other attributes and blank lines may intervene; the
/// search gives up after a few lines so a stray attribute never adopts an
/// unrelated function. The reported line is the `fn` line.
fn discover_rust(path: &str, text: &str) -> Vec<TestCase> {
    let mut tests = Vec::new();
    let mut pending_attr: Option<usize> = None; // lines left to find the fn
    for (line_no, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if is_rust_test_attr(line) {
            pending_attr = Some(6);
            continue;
        }
        if let Some(remaining) = pending_attr {
            if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                pending_attr = remaining.checked_sub(1);
                continue;
            }
            if let Some(name) = rust_fn_name(line) {
                tests.push(TestCase {
                    name,
                    path: path.to_string(),
                    line: line_no,
                    framework: "cargo".to_string(),
                });
            }
            pending_attr = None;
        }
    }
    tests
}

fn is_rust_test_attr(line: &str) -> bool {
    // #[test], #[tokio::test], #[tokio::test(flavor = "multi_thread")],
    // also combined forms like #[cfg_attr(..., tokio::test)] are ignored.
    let Some(inner) = line.strip_prefix("#[").and_then(|s| s.strip_suffix(']')) else {
        return false;
    };
    let inner = inner.trim();
    inner == "test"
        || inner.starts_with("test(")
        || inner == "tokio::test"
        || inner.starts_with("tokio::test(")
        || inner.ends_with("::test")
        || inner.contains("::test(")
}

fn rust_fn_name(line: &str) -> Option<String> {
    let mut s = line;
    loop {
        let before = s;
        for word in ["pub", "async", "unsafe", "const", "extern"] {
            if let Some(rest) = keyword_rest(s, word) {
                s = rest;
                break;
            }
        }
        if let Some(rest) = s.strip_prefix("pub(") {
            if let Some(close) = rest.find(')') {
                s = rest[close + 1..].trim_start();
            }
        }
        if s == before {
            break;
        }
    }
    let rest = keyword_rest(s, "fn")?;
    leading_ident(rest).map(str::to_string)
}

/// Python: `def test_*` and `async def test_*` at any indentation (module
/// functions and `Test*` class methods alike). Helpers not named `test_*`
/// and commented-out defs are ignored.
fn discover_python(path: &str, text: &str) -> Vec<TestCase> {
    let mut tests = Vec::new();
    for (line_no, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.starts_with('#') {
            continue;
        }
        let s = keyword_rest(line, "async").unwrap_or(line);
        if let Some(rest) = keyword_rest(s, "def") {
            if let Some(name) = leading_ident(rest) {
                if name.starts_with("test_") {
                    tests.push(TestCase {
                        name: name.to_string(),
                        path: path.to_string(),
                        line: line_no,
                        framework: "pytest".to_string(),
                    });
                }
            }
        }
    }
    tests
}

/// Jest/Vitest-style: `test('title', ...)`, `it("title", ...)`, including
/// `.only` / `.skip` / `.todo` variants and backtick titles. `describe(...)`
/// suites are containers, not tests, and are skipped.
fn discover_jest(path: &str, text: &str) -> Vec<TestCase> {
    let mut tests = Vec::new();
    for (line_no, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.starts_with("//") || line.starts_with("/*") || line.starts_with('*') {
            continue;
        }
        if let Some(name) = jest_test_name(line) {
            tests.push(TestCase {
                name,
                path: path.to_string(),
                line: line_no,
                framework: "jest".to_string(),
            });
        }
    }
    tests
}

fn jest_test_name(line: &str) -> Option<String> {
    let mut s = line;
    // Optional leading `await` is not valid for test(), but `export` never
    // appears either; accept a bare call only, possibly chained modifiers.
    let head = ["test", "it"]
        .iter()
        .find_map(|kw| keyword_rest(s, kw).map(|rest| (*kw, rest)))?;
    s = head.1;
    loop {
        let mut advanced = false;
        for modifier in [".only", ".skip", ".todo", ".concurrent", ".failing"] {
            if let Some(rest) = s.strip_prefix(modifier) {
                s = rest.trim_start();
                advanced = true;
                break;
            }
        }
        if !advanced {
            break;
        }
    }
    let s = s.strip_prefix('(')?.trim_start();
    let quote = s.chars().next()?;
    if quote != '\'' && quote != '"' && quote != '`' {
        return None;
    }
    // Read the title, honoring backslash escapes; template placeholders in
    // backtick titles are kept verbatim.
    let mut name = String::new();
    let mut chars = s[quote.len_utf8()..].chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(escaped) = chars.next() {
                    name.push(escaped);
                }
            }
            c if c == quote => {
                return if name.is_empty() { None } else { Some(name) };
            }
            c => name.push(c),
        }
    }
    None // unterminated title on this line
}

/// Go: `func TestXxx(t *testing.T)` where the character after `Test` is not
/// a lowercase letter (Go's own convention, so `Testify` helpers and
/// `func Testing(...)` are excluded). Benchmarks/fuzz/examples are not
/// tests for this explorer.
fn discover_go(path: &str, text: &str) -> Vec<TestCase> {
    let mut tests = Vec::new();
    for (line_no, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.starts_with("//") {
            continue;
        }
        let Some(rest) = keyword_rest(line, "func") else {
            continue;
        };
        let Some(name) = leading_ident(rest) else {
            continue;
        };
        if let Some(suffix) = name.strip_prefix("Test") {
            let convention_ok = suffix
                .chars()
                .next()
                .map(|c| !c.is_lowercase())
                .unwrap_or(true);
            if convention_ok {
                tests.push(TestCase {
                    name: name.to_string(),
                    path: path.to_string(),
                    line: line_no,
                    framework: "go".to_string(),
                });
            }
        }
    }
    tests
}

// ---------------------------------------------------------------------------
// Running: argv construction (execution belongs to the surfaces)
// ---------------------------------------------------------------------------

/// Argv to run exactly one test. Unknown frameworks yield an empty argv,
/// which callers must treat as "cannot run" rather than spawning nothing.
pub fn run_argv(tc: &TestCase) -> Vec<String> {
    match tc.framework.as_str() {
        "cargo" => vec!["cargo".into(), "test".into(), "--".into(), tc.name.clone()],
        "pytest" => vec![
            "python3".into(),
            "-m".into(),
            "pytest".into(),
            format!("{}::{}", tc.path, tc.name),
        ],
        "jest" => vec![
            "npx".into(),
            "jest".into(),
            tc.path.clone(),
            "-t".into(),
            tc.name.clone(),
        ],
        "go" => vec![
            "go".into(),
            "test".into(),
            "-run".into(),
            tc.name.clone(),
            "./...".into(),
        ],
        _ => Vec::new(),
    }
}

/// Argv to run a framework's whole suite. Unknown frameworks yield empty.
pub fn run_all_argv(framework: &str) -> Vec<String> {
    match framework {
        "cargo" => vec!["cargo".into(), "test".into()],
        "pytest" => vec!["python3".into(), "-m".into(), "pytest".into()],
        "jest" => vec!["npx".into(), "jest".into()],
        "go" => vec!["go".into(), "test".into(), "./...".into()],
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// Output parsing
// ---------------------------------------------------------------------------

/// Parse `cargo test` output. Counts are summed across every
/// `test result: ok. N passed; N failed; N ignored; ...` line (one per
/// test binary/doc-test suite). Failure names come from both the
/// `---- name stdout ----` sections and the trailing `failures:` lists,
/// de-duplicated.
pub fn parse_cargo_output(text: &str) -> TestRunSummary {
    let mut summary = TestRunSummary::default();
    let mut in_failures_list = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with("test result:") {
            in_failures_list = false;
            summary.passed += count_before(line, "passed");
            summary.failed += count_before(line, "failed");
            summary.ignored += count_before(line, "ignored");
            continue;
        }
        if let Some(name) = line
            .strip_prefix("---- ")
            .and_then(|s| s.strip_suffix(" stdout ----"))
        {
            summary.record_failure(name);
            continue;
        }
        if line == "failures:" {
            in_failures_list = true;
            continue;
        }
        if in_failures_list {
            if line.is_empty() {
                in_failures_list = false;
            } else if !line.contains(' ') {
                // A bare test path, e.g. `tests::flaky_one`.
                summary.record_failure(line);
            } else {
                in_failures_list = false;
            }
        }
    }
    summary
}

/// Parse pytest output. Counts come from the final summary line
/// (`== 3 passed, 1 failed, 2 skipped in 0.12s ==`); `skipped` counts as
/// ignored, `error(s)` as failed. Failure names come from
/// `FAILED path::name - reason` (and `ERROR ...`) lines.
pub fn parse_pytest_output(text: &str) -> TestRunSummary {
    let mut summary = TestRunSummary::default();
    for raw in text.lines() {
        let line = raw.trim();
        for prefix in ["FAILED ", "ERROR "] {
            if let Some(rest) = line.strip_prefix(prefix) {
                if let Some(name) = rest.split_whitespace().next() {
                    summary.record_failure(name);
                }
            }
        }
        // The summary line is the last line carrying counts; later lines
        // overwrite earlier ones so progress chatter cannot win.
        if line.contains(" passed") || line.contains(" failed") {
            if line.contains(" passed") {
                summary.passed = count_before(line, "passed");
            }
            if line.contains(" failed") {
                summary.failed = count_before(line, "failed");
            }
            if line.contains(" skipped") {
                summary.ignored = count_before(line, "skipped");
            }
            if line.contains(" errors") {
                summary.failed += count_before(line, "errors");
            } else if line.contains(" error") {
                summary.failed += count_before(line, "error");
            }
        }
    }
    summary
}

/// The integer immediately preceding ` <word>` in `line`, or 0.
/// `count_before("ok. 12 passed; 1 failed", "passed") == 12`.
fn count_before(line: &str, word: &str) -> usize {
    let needle = format!(" {word}");
    let Some(pos) = line.find(&needle) else {
        return 0;
    };
    let digits: String = line[..pos]
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    digits.parse().unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Shared lexical helpers (mirrors workspace_index; kept local so each core
// module stays self-contained)
// ---------------------------------------------------------------------------

fn extension_of(path: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match file.rfind('.') {
        Some(dot) if dot + 1 < file.len() => file[dot + 1..].to_lowercase(),
        _ => String::new(),
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn keyword_rest<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    let rest = s.strip_prefix(kw)?;
    match rest.chars().next() {
        None => Some(""),
        Some(c) if !is_ident_char(c) => Some(rest.trim_start()),
        _ => None,
    }
}

fn leading_ident(s: &str) -> Option<&str> {
    let mut chars = s.char_indices();
    match chars.next() {
        Some((_, c)) if is_ident_start(c) => {}
        _ => return None,
    }
    let end = s
        .char_indices()
        .find(|(_, c)| !is_ident_char(*c))
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    Some(&s[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(tests: &[TestCase]) -> Vec<(&str, &str, usize)> {
        tests
            .iter()
            .map(|t| (t.framework.as_str(), t.name.as_str(), t.line))
            .collect()
    }

    #[test]
    fn rust_discovers_test_and_tokio_test() {
        let text = "\
#[test]
fn adds_numbers() {}
#[tokio::test]
async fn fetches_data() {}
#[tokio::test(flavor = \"multi_thread\")]
async fn parallel_fetch() {}
fn not_a_test() {}
#[derive(Debug)]
struct Helper;
";
        let tests = discover_in_text("src/lib.rs", text);
        assert_eq!(
            names(&tests),
            vec![
                ("cargo", "adds_numbers", 1),
                ("cargo", "fetches_data", 3),
                ("cargo", "parallel_fetch", 5),
            ]
        );
    }

    #[test]
    fn rust_attr_allows_intervening_attrs_but_not_adoption() {
        let text = "\
#[test]
#[should_panic]
fn panics() {}
#[test]
struct NotAFunction;
fn unrelated() {}
";
        let tests = discover_in_text("a.rs", text);
        assert_eq!(names(&tests), vec![("cargo", "panics", 2)]);
    }

    #[test]
    fn python_discovers_test_functions_and_methods() {
        let text = "\
def test_adds():
    pass
class TestEngine:
    def test_starts(self):
        pass
    async def test_fetches(self):
        pass
    def helper(self):
        pass
# def test_commented(): pass
def attest_nothing():
    pass
";
        let tests = discover_in_text("tests/test_engine.py", text);
        assert_eq!(
            names(&tests),
            vec![
                ("pytest", "test_adds", 0),
                ("pytest", "test_starts", 3),
                ("pytest", "test_fetches", 5),
            ]
        );
    }

    #[test]
    fn jest_discovers_test_and_it_but_not_describe() {
        let text = "\
describe('suite', () => {
  it('renders the panel', () => {});
  test(\"handles clicks\", () => {});
  test.only('focused one', () => {});
  it.skip('not yet', () => {});
  // it('commented out', () => {});
});
";
        let tests = discover_in_text("panel.test.tsx", text);
        assert_eq!(
            names(&tests),
            vec![
                ("jest", "renders the panel", 1),
                ("jest", "handles clicks", 2),
                ("jest", "focused one", 3),
                ("jest", "not yet", 4),
            ]
        );
    }

    #[test]
    fn go_discovers_test_funcs_by_convention() {
        let text = "\
package main
func TestAdd(t *testing.T) {}
func TestServer_Starts(t *testing.T) {}
func TestingHelper() {}
func BenchmarkAdd(b *testing.B) {}
// func TestCommented(t *testing.T) {}
";
        let tests = discover_in_text("main_test.go", text);
        assert_eq!(
            names(&tests),
            vec![("go", "TestAdd", 1), ("go", "TestServer_Starts", 2)]
        );
    }

    #[test]
    fn unknown_extension_discovers_nothing() {
        assert!(discover_in_text("notes.txt", "#[test]\nfn x() {}").is_empty());
        assert!(discover_in_text("Makefile", "test:").is_empty());
    }

    #[test]
    fn run_argv_matches_each_framework() {
        let tc = |framework: &str| TestCase {
            name: "adds_numbers".into(),
            path: "src/lib.rs".into(),
            line: 0,
            framework: framework.into(),
        };
        assert_eq!(
            run_argv(&tc("cargo")),
            vec!["cargo", "test", "--", "adds_numbers"]
        );
        assert_eq!(
            run_argv(&tc("pytest")),
            vec!["python3", "-m", "pytest", "src/lib.rs::adds_numbers"]
        );
        assert_eq!(
            run_argv(&tc("jest")),
            vec!["npx", "jest", "src/lib.rs", "-t", "adds_numbers"]
        );
        assert_eq!(
            run_argv(&tc("go")),
            vec!["go", "test", "-run", "adds_numbers", "./..."]
        );
        assert!(run_argv(&tc("mocha")).is_empty());
    }

    #[test]
    fn run_all_argv_matches_each_framework() {
        assert_eq!(run_all_argv("cargo"), vec!["cargo", "test"]);
        assert_eq!(run_all_argv("pytest"), vec!["python3", "-m", "pytest"]);
        assert_eq!(run_all_argv("jest"), vec!["npx", "jest"]);
        assert_eq!(run_all_argv("go"), vec!["go", "test", "./..."]);
        assert!(run_all_argv("unknown").is_empty());
    }

    #[test]
    fn parse_cargo_sums_binaries_and_collects_failures() {
        let output = "\
running 3 tests
test tests::adds ... ok
test tests::flaky ... FAILED

failures:

---- tests::flaky stdout ----
thread 'tests::flaky' panicked

failures:
    tests::flaky

test result: FAILED. 2 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out

running 1 test
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
";
        let summary = parse_cargo_output(output);
        assert_eq!(summary.passed, 3);
        assert_eq!(summary.failed, 1);
        assert_eq!(summary.ignored, 1);
        assert_eq!(summary.failures, vec!["tests::flaky"]);
    }

    #[test]
    fn parse_pytest_reads_summary_and_failed_lines() {
        let output = "\
tests/test_engine.py::test_adds PASSED
tests/test_engine.py::test_starts FAILED
FAILED tests/test_engine.py::test_starts - AssertionError: boom
============= 1 failed, 4 passed, 2 skipped in 0.12s =============
";
        let summary = parse_pytest_output(output);
        assert_eq!(summary.passed, 4);
        assert_eq!(summary.failed, 1);
        assert_eq!(summary.ignored, 2);
        assert_eq!(summary.failures, vec!["tests/test_engine.py::test_starts"]);
    }

    #[test]
    fn parse_cargo_and_pytest_garbage_is_zeros() {
        assert_eq!(parse_cargo_output("garbage"), TestRunSummary::default());
        assert_eq!(parse_pytest_output(""), TestRunSummary::default());
    }

    #[test]
    fn summary_line_caps_failure_list_for_display() {
        let summary = TestRunSummary {
            passed: 10,
            failed: 7,
            ignored: 1,
            failures: (0..7).map(|i| format!("test_{i}")).collect(),
        };
        let line = summary.summary();
        assert!(line.starts_with("10 passed, 7 failed, 1 ignored"), "{line}");
        assert!(line.contains("+2 more"), "{line}");
        assert_eq!(
            TestRunSummary::default().summary(),
            "0 passed, 0 failed, 0 ignored"
        );
    }

    #[test]
    fn discover_scans_tree_sorted_and_skips_binary() {
        let dir = std::env::temp_dir().join(format!(
            "term-ed-tests-test-{}-discover",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        std::fs::write(dir.join("tests/a.rs"), "#[test]\nfn alpha() {}\n").unwrap();
        std::fs::write(dir.join("tests/b.py"), "def test_beta(): pass\n").unwrap();
        std::fs::write(dir.join("tests/blob.rs"), b"#[test]\nfn hidden() {}\0").unwrap();
        let files = vec![
            "tests/b.py".to_string(),
            "tests/blob.rs".to_string(),
            "tests/a.rs".to_string(),
            "tests/missing.rs".to_string(),
        ];
        let tests = discover(&dir, &files);
        assert_eq!(
            names(&tests),
            vec![("cargo", "alpha", 1), ("pytest", "test_beta", 0)]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---------------------------------------------------------------------------
// UE round 15 (UE-288): structured per-test results + rerun-failed.
// ---------------------------------------------------------------------------

/// Per-test outcome from a structured run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestStatus {
    Passed,
    Failed,
    Ignored,
    Unknown,
}

impl TestStatus {
    pub fn glyph(self) -> &'static str {
        match self {
            TestStatus::Passed => "✓",
            TestStatus::Failed => "✗",
            TestStatus::Ignored => "○",
            TestStatus::Unknown => "?",
        }
    }
}

/// One test's structured result, with duration when the runner reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct TestResult {
    pub name: String,
    pub status: TestStatus,
    pub duration_ms: Option<f64>,
    /// Failure detail lines (panic/assert message), when captured.
    pub detail: String,
}

/// Parse per-test results from runner output (cargo libtest, pytest -v,
/// go test -v, jest). Unlike a summary count, this keeps every
/// test's individual status so the explorer can paint ✓/✗ per test and
/// rerun only failures. Later lines for the same test win.
pub fn parse_results(framework: &str, text: &str) -> Vec<TestResult> {
    let mut parser = StreamingTestParser::new(framework);
    parser.feed_chunk(text);
    parser.finish();
    parser.into_results()
}

/// Argv to rerun only the failed tests, per framework. Empty when there
/// are no failures or the framework cannot filter by name list.
pub fn rerun_failed_argv(framework: &str, results: &[TestResult]) -> Vec<String> {
    let failed: Vec<&str> = results
        .iter()
        .filter(|r| r.status == TestStatus::Failed)
        .map(|r| r.name.as_str())
        .collect();
    if failed.is_empty() {
        return Vec::new();
    }
    match framework {
        "cargo" => {
            let mut argv = vec!["cargo".into(), "test".into(), "--".into()];
            // libtest accepts multiple substring filters.
            argv.extend(
                failed
                    .iter()
                    .map(|n| n.rsplit("::").next().unwrap_or(n).to_string()),
            );
            argv
        }
        "pytest" => {
            let mut argv = vec!["python3".into(), "-m".into(), "pytest".into(), "-v".into()];
            argv.extend(failed.iter().map(|n| n.to_string()));
            argv
        }
        "go" => vec![
            "go".into(),
            "test".into(),
            "./...".into(),
            "-run".into(),
            format!("^({})$", failed.join("|")),
            "-v".into(),
        ],
        "jest" => {
            let mut argv = vec!["npx".into(), "jest".into(), "-t".into()];
            argv.push(failed.join("|"));
            argv
        }
        _ => Vec::new(),
    }
}

/// Merge structured results into discovered cases: status by name match
/// (exact, or discovered name is the last `::` segment of result name).
pub fn status_for(case: &TestCase, results: &[TestResult]) -> TestStatus {
    for r in results {
        if r.name == case.name
            || r.name.rsplit("::").next() == Some(case.name.as_str())
            || r.name.ends_with(&format!("::{}", case.name))
        {
            return r.status;
        }
    }
    TestStatus::Unknown
}

#[cfg(test)]
mod tests_r15 {
    use super::*;

    #[test]
    fn cargo_results_and_rerun() {
        let text = "test a::one ... ok\ntest a::two ... FAILED\ntest a::three ... ignored\n---- a::two stdout ----\nthread panicked at src/lib.rs:1:1:\nassertion failed\n";
        let results = parse_results("cargo", text);
        assert_eq!(results.len(), 3);
        assert_eq!(results[1].status, TestStatus::Failed);
        assert!(results[1].detail.contains("assertion"));
        let argv = rerun_failed_argv("cargo", &results);
        assert_eq!(argv, vec!["cargo", "test", "--", "two"]);
    }

    #[test]
    fn pytest_and_go_results() {
        let py = parse_results(
            "pytest",
            "tests/t.py::test_a PASSED [ 50%]\ntests/t.py::test_b FAILED [100%]\n",
        );
        assert_eq!(py.len(), 2);
        assert_eq!(py[1].status, TestStatus::Failed);
        let go = parse_results("go", "--- PASS: TestA (0.00s)\n--- FAIL: TestB (0.01s)\n");
        assert_eq!(go.len(), 2);
        assert_eq!(rerun_failed_argv("go", &go)[4], "^(TestB)$");
    }
}

// ---------------------------------------------------------------------------
// UE-271/UE-288 (round 40): incremental, line-fed result parsing.
// Previously structured results were parsed from terminal scrollback
// after the run finished. `StreamingTestParser` consumes output as it
// arrives (arbitrary chunk boundaries, including mid-line splits), so
// surfaces can paint per-test ✓/✗ live while the suite is still
// running. `parse_results` is now a thin wrapper over it, so batch and
// streaming parses can never disagree.
// ---------------------------------------------------------------------------

/// Incremental per-test result parser for one framework's output.
/// Feed chunks with [`StreamingTestParser::feed_chunk`] (or whole lines
/// with `feed_line`); each call returns the results that were created
/// or changed by that input, in first-touched order, so a surface can
/// update only those rows. Call `finish` at end-of-stream to flush a
/// final unterminated line.
#[derive(Debug, Clone)]
pub struct StreamingTestParser {
    framework: String,
    results: Vec<TestResult>,
    /// Cargo failure-detail block currently being read
    /// (`---- name stdout ----`).
    current_failure: Option<String>,
    /// Partial line not yet terminated by `\n`.
    partial: String,
    finished: bool,
}

impl StreamingTestParser {
    pub fn new(framework: &str) -> StreamingTestParser {
        StreamingTestParser {
            framework: framework.to_string(),
            results: Vec::new(),
            current_failure: None,
            partial: String::new(),
            finished: false,
        }
    }

    pub fn framework(&self) -> &str {
        &self.framework
    }

    /// All results so far, first-seen order. Later lines for the same
    /// test update its entry in place.
    pub fn results(&self) -> &[TestResult] {
        &self.results
    }

    pub fn into_results(self) -> Vec<TestResult> {
        self.results
    }

    /// Live counts for a status line while the run is in flight.
    pub fn summary(&self) -> TestRunSummary {
        let mut summary = TestRunSummary::default();
        for r in &self.results {
            match r.status {
                TestStatus::Passed => summary.passed += 1,
                TestStatus::Failed => {
                    summary.failed += 1;
                    summary.record_failure(&r.name);
                }
                TestStatus::Ignored => summary.ignored += 1,
                TestStatus::Unknown => {}
            }
        }
        summary
    }

    fn upsert(
        &mut self,
        name: &str,
        status: TestStatus,
        detail: &str,
        touched: &mut Vec<String>,
    ) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if let Some(r) = self.results.iter_mut().find(|r| r.name == name) {
            r.status = status;
            if !detail.is_empty() {
                r.detail = detail.to_string();
            }
        } else {
            self.results.push(TestResult {
                name: name.to_string(),
                status,
                duration_ms: None,
                detail: detail.to_string(),
            });
        }
        if !touched.iter().any(|t| t == name) {
            touched.push(name.to_string());
        }
    }

    fn touched_results(&self, touched: &[String]) -> Vec<TestResult> {
        touched
            .iter()
            .filter_map(|name| self.results.iter().find(|r| &r.name == name).cloned())
            .collect()
    }

    /// Feed one complete line (with or without trailing newline).
    /// Returns results created/changed by this line.
    pub fn feed_line(&mut self, raw: &str) -> Vec<TestResult> {
        let mut touched: Vec<String> = Vec::new();
        self.feed_line_inner(raw, &mut touched);
        self.touched_results(&touched)
    }

    fn feed_line_inner(&mut self, raw: &str, touched: &mut Vec<String>) {
        match self.framework.as_str() {
            "pytest" => {
                for (marker, status) in [
                    (" PASSED", TestStatus::Passed),
                    (" FAILED", TestStatus::Failed),
                    (" SKIPPED", TestStatus::Ignored),
                    (" ERROR", TestStatus::Failed),
                ] {
                    if let Some(idx) = raw.find(marker) {
                        let name = raw[..idx].trim().to_string();
                        if name.contains("::") || name.starts_with("test") {
                            self.upsert(&name, status, "", touched);
                        }
                    }
                }
            }
            "go" => {
                let line = raw.trim();
                for (prefix, status) in [
                    ("--- PASS: ", TestStatus::Passed),
                    ("--- FAIL: ", TestStatus::Failed),
                    ("--- SKIP: ", TestStatus::Ignored),
                ] {
                    if let Some(rest) = line.strip_prefix(prefix) {
                        let name = rest
                            .split_whitespace()
                            .next()
                            .unwrap_or(rest)
                            .to_string();
                        self.upsert(&name, status, "", touched);
                    }
                }
            }
            "jest" => {
                let line = raw.trim();
                let (rest, status) =
                    if let Some(r) = line.strip_prefix("✓ ").or_else(|| line.strip_prefix("√ ")) {
                        (Some(r), TestStatus::Passed)
                    } else if let Some(r) =
                        line.strip_prefix("✕ ").or_else(|| line.strip_prefix("× "))
                    {
                        (Some(r), TestStatus::Failed)
                    } else if let Some(r) = line.strip_prefix("○ ") {
                        (Some(r), TestStatus::Ignored)
                    } else {
                        (None, TestStatus::Unknown)
                    };
                if let Some(rest) = rest {
                    let name = rest.split('(').next().unwrap_or(rest).to_string();
                    self.upsert(&name, status, "", touched);
                }
            }
            _ => {
                // cargo libtest (also the fallback for unknown names,
                // matching the historical parse_results behaviour).
                let line = raw.trim();
                if let Some(rest) = line.strip_prefix("test ")
                    && let Some((name, outcome)) = rest.rsplit_once(" ... ")
                {
                    let status = match outcome.trim() {
                        "ok" => Some(TestStatus::Passed),
                        "FAILED" => Some(TestStatus::Failed),
                        "ignored" => Some(TestStatus::Ignored),
                        _ => None,
                    };
                    if let Some(status) = status {
                        let name = name.to_string();
                        self.upsert(&name, status, "", touched);
                        return;
                    }
                }
                if let Some(rest) = line.strip_prefix("---- ")
                    && let Some(name) = rest.strip_suffix(" stdout ----")
                {
                    self.current_failure = Some(name.trim().to_string());
                    return;
                }
                if let Some(name) = self.current_failure.clone()
                    && (line.contains("panicked at") || line.starts_with("assertion"))
                {
                    let detail = line.to_string();
                    self.upsert(&name, TestStatus::Failed, &detail, touched);
                }
            }
        }
    }

    /// Feed an arbitrary chunk of runner output. Lines may be split
    /// across chunks at any byte boundary that is also a char
    /// boundary; `\r\n` is handled. Returns results created/changed
    /// by the complete lines in this chunk.
    pub fn feed_chunk(&mut self, chunk: &str) -> Vec<TestResult> {
        let mut touched: Vec<String> = Vec::new();
        self.partial.push_str(chunk);
        while let Some(idx) = self.partial.find('\n') {
            let line: String = self.partial.drain(..=idx).collect();
            self.feed_line_inner(line.trim_end_matches(['\n', '\r']), &mut touched);
        }
        self.touched_results(&touched)
    }

    /// Flush any final unterminated line. Idempotent; feeding after
    /// `finish` still works (a new partial line starts).
    pub fn finish(&mut self) -> Vec<TestResult> {
        if self.finished && self.partial.is_empty() {
            return Vec::new();
        }
        self.finished = true;
        if self.partial.is_empty() {
            return Vec::new();
        }
        let line = std::mem::take(&mut self.partial);
        self.feed_line(line.trim_end_matches('\r'))
    }
}

#[cfg(test)]
mod tests_r40_streaming {
    use super::*;

    #[test]
    fn streaming_matches_batch_across_chunk_boundaries() {
        let text = "test a::one ... ok\ntest a::two ... FAILED\ntest a::three ... ignored\n---- a::two stdout ----\nthread panicked at src/lib.rs:1:1:\nassertion failed\n";
        let batch = parse_results("cargo", text);
        // Feed one char at a time: every line is split mid-way.
        let mut parser = StreamingTestParser::new("cargo");
        let mut live_updates = 0;
        for ch in text.chars() {
            live_updates += parser.feed_chunk(&ch.to_string()).len();
        }
        parser.finish();
        assert_eq!(parser.results(), batch.as_slice());
        assert!(live_updates >= 3, "results surfaced before finish");
        let summary = parser.summary();
        assert_eq!((summary.passed, summary.failed, summary.ignored), (1, 1, 1));
        assert_eq!(summary.failures, vec!["a::two".to_string()]);
    }

    #[test]
    fn streaming_live_status_and_unterminated_tail() {
        let mut parser = StreamingTestParser::new("pytest");
        let changed = parser.feed_chunk("tests/t.py::test_a PASSED [ 50%]\ntests/t.py::test_b FAI");
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].status, TestStatus::Passed);
        assert_eq!(parser.summary().passed, 1);
        // Rest of the split line, no trailing newline: finish flushes it.
        assert!(parser.feed_chunk("LED [100%]").is_empty());
        let flushed = parser.finish();
        assert_eq!(flushed.len(), 1);
        assert_eq!(flushed[0].status, TestStatus::Failed);
        assert_eq!(parser.results().len(), 2);
        assert!(parser.finish().is_empty(), "finish is idempotent");
    }

    #[test]
    fn streaming_go_and_jest_lines() {
        let mut go = StreamingTestParser::new("go");
        assert_eq!(go.feed_line("--- PASS: TestA (0.00s)").len(), 1);
        assert_eq!(go.feed_line("--- FAIL: TestB (0.01s)")[0].name, "TestB");
        let mut jest = StreamingTestParser::new("jest");
        jest.feed_chunk("✓ adds numbers (3 ms)\r\n✕ divides (1 ms)\r\n");
        assert_eq!(jest.results().len(), 2);
        assert_eq!(jest.summary().failed, 1);
        // Batch entry point agrees with streaming for these too.
        assert_eq!(
            parse_results("jest", "✓ adds numbers (3 ms)\n✕ divides (1 ms)\n"),
            jest.into_results()
        );
    }
}

// ---------------------------------------------------------------------------
// UE-271/UE-288 (round 41): structured runner — spawn argv directly (no
// terminal shell, no scrollback scraping), stream stdout+stderr lines
// into StreamingTestParser as they arrive.
// ---------------------------------------------------------------------------

/// Argv for a structured (stream-parsed) run of `framework`.
pub fn structured_argv(framework: &str) -> Vec<String> {
    match framework {
        "go" => vec!["go".into(), "test".into(), "./...".into(), "-v".into()],
        "jest" => vec!["npx".into(), "jest".into(), "--verbose".into()],
        "pytest" => vec!["python3".into(), "-m".into(), "pytest".into(), "-v".into()],
        _ => vec!["cargo".into(), "test".into()],
    }
}

/// Paint-ready status rows (label, hint, payload) shared by both
/// surfaces' list panel; `running` marks the live state in the header.
pub fn status_rows(
    results: &[TestResult],
    running: bool,
) -> Vec<(String, String, String)> {
    let count = |s: TestStatus| results.iter().filter(|r| r.status == s).count();
    let mut rows = vec![(
        format!(
            "🧪 {} passed, {} failed, {} ignored ({} total){}",
            count(TestStatus::Passed),
            count(TestStatus::Failed),
            count(TestStatus::Ignored),
            results.len(),
            if running { " — running…" } else { "" }
        ),
        "Enter on a failure copies its detail".into(),
        String::new(),
    )];
    for r in results {
        rows.push((
            format!("{} {}", r.status.glyph(), r.name),
            r.detail.clone(),
            r.name.clone(),
        ));
    }
    rows
}

enum RunEvent {
    Chunk(String),
    Eof,
    Exit(Option<i32>),
}

/// One structured test run in flight. Owns the child process; reader
/// threads forward stdout/stderr lines over a channel, `poll` (UI
/// tick, never blocks) feeds them to the parser and reports whether
/// anything changed. Finished only after exit AND both pipes EOF, so
/// no trailing result line is lost to thread scheduling.
pub struct StructuredTestRun {
    framework: String,
    argv: Vec<String>,
    parser: StreamingTestParser,
    rx: std::sync::mpsc::Receiver<RunEvent>,
    child: std::sync::Arc<std::sync::Mutex<Option<std::process::Child>>>,
    eofs: usize,
    exit_code: Option<Option<i32>>,
    output_lines: Vec<String>,
}

impl StructuredTestRun {
    pub fn spawn(framework: &str, argv: &[String], cwd: &Path) -> Result<Self, String> {
        let (program, args) = argv.split_first().ok_or("empty test argv")?;
        let mut child = std::process::Command::new(program)
            .args(args)
            .current_dir(cwd)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("{program}: {e}"))?;
        let (tx, rx) = std::sync::mpsc::channel::<RunEvent>();
        for pipe in [
            child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
            child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let tx = tx.clone();
            std::thread::spawn(move || {
                use std::io::BufRead;
                for line in std::io::BufReader::new(pipe).lines() {
                    match line {
                        Ok(line) => {
                            if tx.send(RunEvent::Chunk(format!("{line}\n"))).is_err() {
                                return;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let _ = tx.send(RunEvent::Eof);
            });
        }
        let child = std::sync::Arc::new(std::sync::Mutex::new(Some(child)));
        {
            let child = std::sync::Arc::clone(&child);
            std::thread::spawn(move || loop {
                let status = {
                    let mut guard = child.lock().unwrap_or_else(|p| p.into_inner());
                    match guard.as_mut() {
                        Some(c) => c.try_wait(),
                        None => return,
                    }
                };
                match status {
                    Ok(Some(status)) => {
                        let _ = tx.send(RunEvent::Exit(status.code()));
                        return;
                    }
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
                    Err(_) => {
                        let _ = tx.send(RunEvent::Exit(None));
                        return;
                    }
                }
            });
        }
        Ok(StructuredTestRun {
            framework: framework.to_string(),
            argv: argv.to_vec(),
            parser: StreamingTestParser::new(framework),
            rx,
            child,
            eofs: 0,
            exit_code: None,
            output_lines: Vec::new(),
        })
    }

    /// Drain available output into the parser. True when results,
    /// output, or run state changed (surface should repaint).
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(event) = self.rx.try_recv() {
            changed = true;
            match event {
                RunEvent::Chunk(chunk) => {
                    self.parser.feed_chunk(&chunk);
                    for line in chunk.lines() {
                        self.output_lines.push(line.to_string());
                    }
                    if self.output_lines.len() > 2000 {
                        let excess = self.output_lines.len() - 2000;
                        self.output_lines.drain(..excess);
                    }
                }
                RunEvent::Eof => self.eofs += 1,
                RunEvent::Exit(code) => self.exit_code = Some(code),
            }
        }
        if self.is_finished() {
            self.parser.finish();
        }
        changed
    }

    pub fn is_finished(&self) -> bool {
        self.exit_code.is_some() && self.eofs >= 2
    }

    pub fn exit_code(&self) -> Option<Option<i32>> {
        self.exit_code
    }

    pub fn framework(&self) -> &str {
        &self.framework
    }

    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    pub fn results(&self) -> &[TestResult] {
        self.parser.results()
    }

    pub fn summary(&self) -> TestRunSummary {
        self.parser.summary()
    }

    pub fn output_lines(&self) -> &[String] {
        &self.output_lines
    }

    /// Argv rerunning only this run's failures (empty when none).
    pub fn rerun_failed_argv(&self) -> Vec<String> {
        rerun_failed_argv(&self.framework, self.parser.results())
    }

    pub fn kill(&mut self) {
        if let Ok(mut guard) = self.child.lock()
            && let Some(child) = guard.as_mut()
        {
            let _ = child.kill();
        }
    }
}

#[cfg(test)]
mod tests_r41_structured_run {
    use super::*;

    #[test]
    fn structured_argv_and_status_rows() {
        assert_eq!(structured_argv("cargo"), vec!["cargo", "test"]);
        assert_eq!(structured_argv("go")[3], "-v");
        let results = parse_results("cargo", "test a::one ... ok\ntest a::two ... FAILED\n");
        let rows = status_rows(&results, true);
        assert!(rows[0].0.contains("1 passed, 1 failed"));
        assert!(rows[0].0.contains("running"));
        assert_eq!(rows[2].2, "a::two");
    }

    #[test]
    fn spawn_streams_results_without_shell_or_scrollback() {
        // Direct argv (sh only as the fixture program): lines arrive
        // via pipes and are parsed live, exit code recorded.
        let argv: Vec<String> = [
            "sh",
            "-c",
            "printf 'test a::one ... ok\\ntest a::two ... FAILED\\n'; exit 3",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let mut run =
            StructuredTestRun::spawn("cargo", &argv, Path::new(".")).expect("spawn sh fixture");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !run.is_finished() {
            run.poll();
            assert!(std::time::Instant::now() < deadline, "run never finished");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        run.poll();
        assert_eq!(run.exit_code(), Some(Some(3)));
        assert_eq!(run.results().len(), 2);
        assert_eq!(run.summary().failed, 1);
        assert_eq!(run.rerun_failed_argv(), vec!["cargo", "test", "--", "two"]);
        assert!(run.output_lines().iter().any(|l| l.contains("a::one")));
    }
}

// ---------------------------------------------------------------------------
// Round 42: generated-test run wiring — argv for exactly the generated
// characterization module and honest outcome evaluation for the
// self-writing-test loop (generate -> write -> run -> verify).
// ---------------------------------------------------------------------------

/// Argv running only generated characterization tests (cargo filter
/// matches the module name the generator appends).
pub fn generated_tests_argv() -> Vec<String> {
    vec![
        "cargo".into(),
        "test".into(),
        "--".into(),
        "generated_characterization".into(),
    ]
}

/// Outcome of a generated-test run, evaluated for the verify gate:
/// verified only when the runner exited 0, nothing failed, and at
/// least the runnable generated tests actually passed (skeletons and
/// empty runs can never verify).
#[derive(Clone, Debug, PartialEq)]
pub struct GeneratedRunOutcome {
    pub passed: usize,
    pub failed: usize,
    pub exit_code: Option<i32>,
    pub runnable: usize,
    pub verified: bool,
    pub detail: String,
}

pub fn evaluate_generated_run(
    summary: &TestRunSummary,
    exit_code: Option<i32>,
    runnable: usize,
) -> GeneratedRunOutcome {
    let verified =
        exit_code == Some(0) && summary.failed == 0 && runnable > 0 && summary.passed >= runnable;
    let detail = if verified {
        format!(
            "{} generated test(s) passed, runner exit 0 — verified",
            summary.passed
        )
    } else if runnable == 0 {
        "no runnable generated tests (skeletons only) — cannot verify".into()
    } else if exit_code != Some(0) {
        format!("runner exit {exit_code:?} — cannot verify")
    } else {
        format!(
            "{} passed / {} failed for {runnable} runnable — not verified",
            summary.passed, summary.failed
        )
    };
    GeneratedRunOutcome {
        passed: summary.passed,
        failed: summary.failed,
        exit_code,
        runnable,
        verified,
        detail,
    }
}

/// Generated characterization cases among discovered tests (name or
/// path carries the generator's marker), for the test explorer panel.
pub fn generated_cases(cases: &[TestCase]) -> Vec<&TestCase> {
    cases
        .iter()
        .filter(|c| {
            c.name.contains("characterization") || c.path.contains("generated_characterization")
        })
        .collect()
}

#[cfg(test)]
mod tests_r42_generated_run {
    use super::*;

    #[test]
    fn generated_argv_and_outcome_gate() {
        assert_eq!(generated_tests_argv()[3], "generated_characterization");
        let green = TestRunSummary {
            passed: 2,
            failed: 0,
            ignored: 0,
            failures: Vec::new(),
        };
        assert!(evaluate_generated_run(&green, Some(0), 2).verified);
        assert!(!evaluate_generated_run(&green, Some(101), 2).verified);
        assert!(!evaluate_generated_run(&green, Some(0), 0).verified);
        assert!(!evaluate_generated_run(&green, Some(0), 3).verified);
        let red = TestRunSummary {
            passed: 1,
            failed: 1,
            ignored: 0,
            failures: Vec::new(),
        };
        let outcome = evaluate_generated_run(&red, Some(0), 2);
        assert!(!outcome.verified);
        assert!(outcome.detail.contains("not verified"));
    }

    #[test]
    fn generated_cases_filter() {
        let cases = vec![
            TestCase {
                name: "add_characterization".into(),
                path: "src/math.rs".into(),
                line: 10,
                framework: "cargo".into(),
            },
            TestCase {
                name: "hand_written".into(),
                path: "src/math.rs".into(),
                line: 20,
                framework: "cargo".into(),
            },
        ];
        assert_eq!(generated_cases(&cases).len(), 1);
    }
}
