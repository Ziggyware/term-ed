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

/// Parse captured output for `framework`; unknown frameworks yield zeros.
pub fn parse_output(framework: &str, text: &str) -> TestRunSummary {
    match framework {
        "cargo" => parse_cargo_output(text),
        "pytest" => parse_pytest_output(text),
        "jest" => parse_jest_output(text),
        "go" => parse_go_output(text),
        _ => TestRunSummary::default(),
    }
}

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

/// Parse Jest output: `Tests: 1 failed, 2 skipped, 40 passed, 43 total`
/// plus `✕ title` / `FAIL path` failure markers.
fn parse_jest_output(text: &str) -> TestRunSummary {
    let mut summary = TestRunSummary::default();
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("Tests:") {
            summary.passed = count_before(rest, "passed");
            summary.failed = count_before(rest, "failed");
            summary.ignored = count_before(rest, "skipped") + count_before(rest, "todo");
        }
        if let Some(name) = line.strip_prefix("✕ ").or_else(|| line.strip_prefix("× ")) {
            // Strip trailing duration like "(12 ms)".
            let name = name.split(" (").next().unwrap_or(name);
            summary.record_failure(name);
        }
    }
    summary
}

/// Parse `go test -v` output: `--- PASS: TestX`, `--- FAIL: TestY`,
/// `--- SKIP: TestZ` lines. Non-verbose output carries no per-test lines,
/// so it honestly parses to zeros plus any `FAIL` package lines as names.
fn parse_go_output(text: &str) -> TestRunSummary {
    let mut summary = TestRunSummary::default();
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("--- PASS:") {
            let _ = rest;
            summary.passed += 1;
        } else if let Some(rest) = line.strip_prefix("--- FAIL:") {
            summary.failed += 1;
            if let Some(name) = rest.split_whitespace().next() {
                summary.record_failure(name);
            }
        } else if line.starts_with("--- SKIP:") {
            summary.ignored += 1;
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
    fn parse_output_dispatches_and_unknown_is_zeros() {
        let jest = parse_output(
            "jest",
            "  ✕ renders the panel (12 ms)\nTests:       1 failed, 2 skipped, 40 passed, 43 total\n",
        );
        assert_eq!((jest.passed, jest.failed, jest.ignored), (40, 1, 2));
        assert_eq!(jest.failures, vec!["renders the panel"]);

        let go = parse_output(
            "go",
            "--- PASS: TestAdd (0.00s)\n--- FAIL: TestStart (0.01s)\n--- SKIP: TestSlow (0.00s)\nFAIL\n",
        );
        assert_eq!((go.passed, go.failed, go.ignored), (1, 1, 1));
        assert_eq!(go.failures, vec!["TestStart"]);

        assert_eq!(
            parse_output("mocha", "10 passing"),
            TestRunSummary::default()
        );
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
/// go test -v, jest). Unlike [`parse_output`] counts, this keeps every
/// test's individual status so the explorer can paint ✓/✗ per test and
/// rerun only failures. Later lines for the same test win.
pub fn parse_results(framework: &str, text: &str) -> Vec<TestResult> {
    let mut results: Vec<TestResult> = Vec::new();
    let mut upsert = |name: &str, status: TestStatus, detail: &str| {
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        if let Some(r) = results.iter_mut().find(|r| r.name == name) {
            r.status = status;
            if !detail.is_empty() {
                r.detail = detail.to_string();
            }
        } else {
            results.push(TestResult {
                name,
                status,
                duration_ms: None,
                detail: detail.to_string(),
            });
        }
    };
    match framework {
        "pytest" => {
            for line in text.lines() {
                // path::test_name PASSED [ 50%]  /  FAILED / SKIPPED / ERROR
                for (marker, status) in [
                    (" PASSED", TestStatus::Passed),
                    (" FAILED", TestStatus::Failed),
                    (" SKIPPED", TestStatus::Ignored),
                    (" ERROR", TestStatus::Failed),
                ] {
                    if let Some(idx) = line.find(marker) {
                        let name = line[..idx].trim();
                        if name.contains("::") || name.starts_with("test") {
                            upsert(name, status, "");
                        }
                    }
                }
            }
        }
        "go" => {
            for line in text.lines() {
                let line = line.trim();
                for (prefix, status) in [
                    ("--- PASS: ", TestStatus::Passed),
                    ("--- FAIL: ", TestStatus::Failed),
                    ("--- SKIP: ", TestStatus::Ignored),
                ] {
                    if let Some(rest) = line.strip_prefix(prefix) {
                        let name = rest.split_whitespace().next().unwrap_or(rest);
                        upsert(name, status, "");
                    }
                }
            }
        }
        "jest" => {
            for line in text.lines() {
                let line = line.trim();
                if let Some(rest) = line.strip_prefix("✓ ").or_else(|| line.strip_prefix("√ ")) {
                    upsert(rest.split('(').next().unwrap_or(rest), TestStatus::Passed, "");
                } else if let Some(rest) = line.strip_prefix("✕ ").or_else(|| line.strip_prefix("× ")) {
                    upsert(rest.split('(').next().unwrap_or(rest), TestStatus::Failed, "");
                } else if let Some(rest) = line.strip_prefix("○ ") {
                    upsert(rest.split('(').next().unwrap_or(rest), TestStatus::Ignored, "");
                }
            }
        }
        _ => {
            // cargo libtest: `test module::name ... ok|FAILED|ignored`
            let mut current_failure: Option<String> = None;
            for line in text.lines() {
                let line = line.trim();
                if let Some(rest) = line.strip_prefix("test ")
                    && let Some((name, outcome)) = rest.rsplit_once(" ... ")
                {
                    let status = match outcome.trim() {
                        "ok" => TestStatus::Passed,
                        "FAILED" => TestStatus::Failed,
                        "ignored" => TestStatus::Ignored,
                        _ => continue,
                    };
                    upsert(name, status, "");
                    continue;
                }
                // Failure detail block: `---- module::name stdout ----`
                if let Some(rest) = line.strip_prefix("---- ")
                    && let Some(name) = rest.strip_suffix(" stdout ----")
                {
                    current_failure = Some(name.trim().to_string());
                    continue;
                }
                if let Some(name) = &current_failure
                    && (line.contains("panicked at") || line.starts_with("assertion"))
                {
                    let name = name.clone();
                    upsert(&name, TestStatus::Failed, line);
                }
            }
        }
    }
    results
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
            argv.extend(failed.iter().map(|n| {
                n.rsplit("::").next().unwrap_or(n).to_string()
            }));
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
        let py = parse_results("pytest", "tests/t.py::test_a PASSED [ 50%]\ntests/t.py::test_b FAILED [100%]\n");
        assert_eq!(py.len(), 2);
        assert_eq!(py[1].status, TestStatus::Failed);
        let go = parse_results("go", "--- PASS: TestA (0.00s)\n--- FAIL: TestB (0.01s)\n");
        assert_eq!(go.len(), 2);
        assert_eq!(rerun_failed_argv("go", &go)[4], "^(TestB)$");
    }
}
