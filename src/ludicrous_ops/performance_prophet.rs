//! 14. Performance prophet: loop/IO antipattern scanning.
#[allow(unused_imports)]
use super::*;

// ============================================================ 14. performance

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Finding {
    pub(super) category: &'static str,
    pub(super) severity: u32, // 1..=10
    pub(super) file: String,
    pub(super) line: usize,
    pub(super) snippet: String,
}

pub(super) fn perf_fix(category: &str) -> (&'static str, &'static str) {
    // (gain class, concrete fix)
    match category {
        "alloc-in-loop" => (
            "allocations ∝ iterations → ~constant; often 2–10× in hot loops",
            "hoist the allocation out of the loop and clear/reuse it (String::clear, Vec::clear, write! into a reused buffer)",
        ),
        "clone-in-loop" => (
            "copies ∝ iterations; large when the cloned value is big",
            "borrow instead of cloning, or clone once before the loop; use Rc/Arc only if ownership truly must be shared",
        ),
        "nested-loop" => (
            "O(n²) → O(n) or O(n log n); biggest wins as n grows",
            "build a HashMap/HashSet index before the outer loop, or sort + two-pointer merge",
        ),
        "linear-scan-in-loop" => (
            "O(n²) hidden inside a helper call",
            "precompute a HashSet/HashMap for membership/lookup, or binary_search a sorted slice",
        ),
        "sort-in-loop" => (
            "O(n² log n) → O(n log n)",
            "sort once outside the loop; if inserting incrementally, use a binary heap / BTreeMap",
        ),
        "regex-in-loop" => (
            "compilation dwarfs matching cost",
            "compile the Regex once (LazyLock/static) and reuse it",
        ),
        "lock-in-loop" => (
            "contention + syscall-ish overhead per iteration",
            "hold the lock across the loop if safe, or batch the work under one acquisition",
        ),
        "sync-io-in-render" => (
            "frame budget: one blocking read can cost whole frames (16ms+)",
            "move IO off the render path: load once, cache, or fetch on a worker and poll a channel",
        ),
        "sync-io-in-loop" => (
            "syscalls ∝ iterations",
            "batch the IO (one read/write, buffered writer) or hoist it out of the loop",
        ),
        "unbounded-collect" => (
            "memory ∝ input size; OOM risk on hostile/large input",
            "stream instead of collecting, or add .take(limit) / pagination / chunking",
        ),
        _ => (
            "varies",
            "profile first, then apply the standard fix for this pattern",
        ),
    }
}

pub(super) struct LoopCtx {
    pub(super) entry_depth: i32,
    pub(super) indent: usize,
    pub(super) expires: Option<usize>,
}

pub(super) fn is_loop_header(code: &str, ext: &str) -> bool {
    let t = code.trim_start();
    if ext == "py" {
        return (t.starts_with("for ") || t.starts_with("while ")) && t.ends_with(':');
    }
    t.starts_with("for ")
        || t.starts_with("for(")
        || t.starts_with("while ")
        || t.starts_with("while(")
        || t.starts_with("loop {")
        || t.contains(".for_each(")
        || t.contains(" for ")
        || t.contains("{for ")
        || t.contains("; for ")
        || t.contains(" while ")
        || t.contains("for (")
        || t.contains("while (")
}

pub(super) fn scan_text_perf(file: &str, text: &str, ext: &str) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut depth: i32 = 0;
    let mut loops: Vec<LoopCtx> = Vec::new();
    let mut current_fn = String::new();
    let lines: Vec<&str> = text.lines().collect();
    for (idx, raw) in lines.iter().enumerate() {
        if findings.len() >= MAX_FINDINGS {
            break;
        }
        let lineno = idx + 1;
        let code = strip_line_comment(raw, ext);
        let t = code.trim();
        if t.is_empty() {
            continue;
        }
        let indent = raw.len() - raw.trim_start().len();
        // Track enclosing function for render-context detection.
        for kw in ["fn ", "function ", "def "] {
            if let Some(pos) = t.find(kw)
                && let Some((name, _)) = ident_at(t, pos + kw.len())
            {
                current_fn = name.to_lowercase();
            }
        }
        // Expire loop contexts we have left.
        loops.retain(|ctx| {
            if let Some(exp) = ctx.expires
                && lineno > exp
            {
                return false;
            }
            if ext == "py" {
                indent > ctx.indent || (is_loop_header(code, ext) && indent > ctx.indent)
            } else {
                ctx.entry_depth <= depth
            }
        });
        let loop_header = is_loop_header(code, ext);
        let in_loop = !loops.is_empty() || (loop_header && code.contains('{'));
        let nested = loop_header && !loops.is_empty();
        let render_ctx = ["render", "draw", "paint", "frame", "ui_", "_ui", "present"]
            .iter()
            .any(|n| current_fn.contains(n));
        let push = |category: &'static str, severity: u32, findings: &mut Vec<Finding>| {
            findings.push(Finding {
                category,
                severity,
                file: file.to_string(),
                line: lineno,
                snippet: trunc(t, 110),
            });
        };
        if nested {
            push("nested-loop", 9, &mut findings);
        }
        if in_loop {
            if code.contains(".clone()") || code.contains(".to_owned()") {
                push("clone-in-loop", 7, &mut findings);
            }
            let alloc_tokens = [
                "Vec::new()",
                "String::new()",
                "format!(",
                "vec![",
                "Box::new(",
                ".to_string()",
                "HashMap::new()",
                "HashSet::new()",
                "new Array",
                "Array.from(",
            ];
            if alloc_tokens.iter().any(|tok| code.contains(tok)) {
                push("alloc-in-loop", 7, &mut findings);
            }
            if [".contains(", ".position(", ".iter().any(", ".iter().find("]
                .iter()
                .any(|tok| code.contains(tok))
                && !loop_header
            {
                push("linear-scan-in-loop", 8, &mut findings);
            }
            if code.contains(".sort") || code.contains("sorted(") {
                push("sort-in-loop", 8, &mut findings);
            }
            if code.contains("Regex::new")
                || code.contains("new RegExp")
                || code.contains("re.compile")
            {
                push("regex-in-loop", 8, &mut findings);
            }
            if code.contains(".lock()")
                || code.contains(".read().unwrap")
                || code.contains(".write().unwrap")
            {
                push("lock-in-loop", 6, &mut findings);
            }
        }
        let sync_io = [
            "fs::read",
            "fs::write",
            "File::open",
            "File::create",
            "read_to_string",
            "read_dir",
            "thread::sleep",
            "TcpStream::connect",
            "readFileSync",
            "writeFileSync",
            "open(",
        ]
        .iter()
        .any(|tok| code.contains(tok))
            && !(ext == "py" && code.contains("open(") && !render_ctx && !in_loop);
        if sync_io && render_ctx {
            push("sync-io-in-render", 10, &mut findings);
        } else if sync_io && in_loop {
            push("sync-io-in-loop", 8, &mut findings);
        }
        if code.contains(".collect()") || code.contains(".collect::<") {
            let window: String = lines[idx.saturating_sub(3)..=idx].join(" ");
            let bounded = window.contains(".take(")
                || window.contains("limit")
                || window.contains(".chunks(");
            if !bounded {
                let sev = if window.contains("read_dir") || window.contains(".lines()") || in_loop {
                    7
                } else {
                    5
                };
                push("unbounded-collect", sev, &mut findings);
            }
        }
        // Push this loop for following lines.
        if loop_header {
            let opens = code.matches('{').count() as i32;
            loops.push(LoopCtx {
                entry_depth: depth + opens.max(0),
                indent,
                expires: if opens == 0 && ext != "py" {
                    Some(lineno + 1)
                } else {
                    None
                },
            });
        }
        depth += code.matches('{').count() as i32 - code.matches('}').count() as i32;
        if depth < 0 {
            depth = 0;
        }
    }
    findings
}

/// 14 · Scan the workspace (optional `input` = file-path filter) for hot-path
/// anti-patterns, ranked by severity × frequency.
pub fn performance_prophet(
    root: &Path,
    input: &str,
    _active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let filter = if input.trim().is_empty() {
        None
    } else {
        Some(input.trim())
    };
    let files = walk_sources(root, filter);
    if files.is_empty() {
        row(
            &mut rows,
            "14 · Performance prophet — no source files matched",
            match filter {
                Some(f) => format!(
                    "filter '{f}' matched nothing under the workspace (bounded walk, build/vendor dirs skipped)"
                ),
                None => "no .rs/.ts/.js/.py/... files found under the workspace".to_string(),
            },
        );
        return rows;
    }
    let mut all: Vec<Finding> = Vec::new();
    let mut total_lines = 0usize;
    for path in &files {
        if all.len() >= MAX_FINDINGS {
            break;
        }
        let Some(text) = read_bounded(path) else {
            continue;
        };
        total_lines += text.lines().count();
        all.extend(scan_text_perf(&rel(root, path), &text, &ext_of(path)));
    }
    if all.is_empty() {
        row(
            &mut rows,
            format!(
                "14 · Performance prophet — clean sweep ({} files, {} lines)",
                files.len(),
                total_lines
            ),
            "no alloc/clone-in-loop, nested loops, sync-IO-in-render, or unbounded collect found; profile before optimizing further",
        );
        return rows;
    }
    let mut freq: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut by_cat: BTreeMap<&str, usize> = BTreeMap::new();
    for f in &all {
        *freq
            .entry((f.category.to_string(), f.file.clone()))
            .or_default() += 1;
        *by_cat.entry(f.category).or_default() += 1;
    }
    let rank = |f: &Finding| -> u32 {
        f.severity * 10
            + (freq
                .get(&(f.category.to_string(), f.file.clone()))
                .copied()
                .unwrap_or(1)
                .min(10) as u32)
    };
    all.sort_by(|a, b| {
        rank(b)
            .cmp(&rank(a))
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });
    let summary = by_cat
        .iter()
        .map(|(c, n)| format!("{c}×{n}"))
        .collect::<Vec<_>>()
        .join(", ");
    row(
        &mut rows,
        format!(
            "14 · Performance prophet — {} finding(s) in {} files / {} lines",
            all.len(),
            files.len(),
            total_lines
        ),
        format!(
            "ranked severity × frequency: {summary}. Heuristic scan — confirm hotness with a profiler before rewriting"
        ),
    );
    for f in all.iter().take(60) {
        let (gain, fix) = perf_fix(f.category);
        row(
            &mut rows,
            format!(
                "{}:{} — {} (severity {}/10)",
                f.file, f.line, f.category, f.severity
            ),
            format!("`{}` · gain: {gain} · fix: {fix}", f.snippet),
        );
    }
    if all.len() > 60 {
        row(
            &mut rows,
            format!("…and {} more findings", all.len() - 60),
            "pass a file-path filter as input to narrow the scan",
        );
    }
    rows
}


#[cfg(test)]
mod tests {
    use super::super::*;

    // ---- 14 performance prophet ----

    #[test]
    fn scanner_finds_loop_antipatterns() {
        let src = "fn f(items: Vec<String>, needles: Vec<String>) {\n\
                   \x20   for item in &items {\n\
                   \x20       let copy = item.clone();\n\
                   \x20       let s = format!(\"{copy}\");\n\
                   \x20       for n in &needles {\n\
                   \x20           println!(\"{n}\");\n\
                   \x20       }\n\
                   \x20       if needles.contains(item) {}\n\
                   \x20   }\n\
                   }\n";
        let findings = scan_text_perf("a.rs", src, "rs");
        let cats: Vec<&str> = findings.iter().map(|f| f.category).collect();
        assert!(cats.contains(&"clone-in-loop"), "{cats:?}");
        assert!(cats.contains(&"alloc-in-loop"), "{cats:?}");
        assert!(cats.contains(&"nested-loop"), "{cats:?}");
        assert!(cats.contains(&"linear-scan-in-loop"), "{cats:?}");
        // Line numbers are real.
        let clone = findings
            .iter()
            .find(|f| f.category == "clone-in-loop")
            .unwrap();
        assert_eq!(clone.line, 3);
    }

    #[test]
    fn scanner_flags_sync_io_in_render_and_unbounded_collect() {
        let src = "fn render_frame(&self) {\n\
                   \x20   let data = std::fs::read_to_string(\"x.txt\").unwrap();\n\
                   \x20   let all: Vec<_> = data.lines().collect();\n\
                   }\n\
                   fn bounded(it: impl Iterator<Item = i32>) -> Vec<i32> {\n\
                   \x20   it.take(10).collect()\n\
                   }\n";
        let findings = scan_text_perf("ui.rs", src, "rs");
        let cats: Vec<&str> = findings.iter().map(|f| f.category).collect();
        assert!(cats.contains(&"sync-io-in-render"), "{cats:?}");
        assert_eq!(
            cats.iter().filter(|c| **c == "unbounded-collect").count(),
            1,
            "{cats:?}"
        );
    }

    #[test]
    fn prophet_respects_file_filter() {
        let root = temp_root("perf");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/hot.rs"),
            "fn f(v: Vec<String>) { for x in &v { let _ = x.clone(); } }\n",
        )
        .unwrap();
        fs::write(root.join("src/cold.rs"), "fn g() {}\n").unwrap();
        let rows = performance_prophet(&root, "cold.rs", None);
        assert!(rows[0].0.contains("clean sweep"), "{rows:?}");
        let rows = performance_prophet(&root, "", None);
        assert!(
            rows.iter()
                .any(|(t, _)| t.contains("clone-in-loop") && t.contains("hot.rs")),
            "{rows:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

}
