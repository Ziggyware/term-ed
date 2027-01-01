//! 12. Test synthesizer: signature parsing, edge values, generated tests.
#[allow(unused_imports)]
use super::*;

// ================================================================ 12. tests

#[derive(Debug, Clone, PartialEq)]
pub(super) struct FnSig {
    pub(super) name: String,
    pub(super) params: Vec<(String, String)>, // (name, type)
    pub(super) ret: String,
    pub(super) line: usize,
    pub(super) lang: &'static str,
    pub(super) body_ops: usize, // operators/branches in body ≈ mutant sites
    pub(super) existing_asserts: usize,
}

pub(super) fn parse_params_rust(inner: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for part in split_top_level(inner, ',') {
        let p = part.trim();
        if p.is_empty() || p == "self" || p == "&self" || p == "&mut self" || p.starts_with("self:")
        {
            continue;
        }
        if let Some((name, ty)) = p.split_once(':') {
            let name = name
                .trim()
                .trim_start_matches("mut ")
                .trim_start_matches('&')
                .trim();
            // Pattern params like `(a, b): (i32, i32)` get a synthetic name.
            let name = if name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !name.is_empty()
            {
                name.to_string()
            } else {
                format!("arg{}", out.len())
            };
            out.push((name, ty.trim().to_string()));
        } else {
            out.push((format!("arg{}", out.len()), p.to_string()));
        }
    }
    out
}

pub(super) fn count_body_stats(text: &str, after_sig: usize) -> (usize, usize) {
    let rest = &text[after_sig.min(text.len())..];
    let Some(brace) = rest.find('{') else {
        return (0, 0);
    };
    if rest[..brace].contains(';') {
        return (0, 0); // declaration only
    }
    let Some((body, _)) = balanced(rest, brace) else {
        return (0, 0);
    };
    let ops = [
        "+", "-", "*", "/", "%", "==", "!=", "<=", ">=", "&&", "||", " if ", " match ", "?",
    ]
    .iter()
    .map(|op| body.matches(op).count())
    .sum();
    let asserts = body.matches("assert").count();
    (ops, asserts)
}

pub(super) fn parse_rust_functions(text: &str) -> Vec<FnSig> {
    let mut out = Vec::new();
    let mut search = 0usize;
    while out.len() < MAX_FUNCTIONS {
        let Some(rel_i) = text[search..].find("fn ") else {
            break;
        };
        let at = search + rel_i;
        search = at + 3;
        // Must be a keyword boundary, not e.g. `myfn `.
        if at > 0 {
            let prev = text.as_bytes()[at - 1] as char;
            if prev.is_ascii_alphanumeric() || prev == '_' {
                continue;
            }
        }
        let name_start = skip_ws(text, at + 3);
        let Some((name, after_name)) = ident_at(text, name_start) else {
            continue;
        };
        if name.starts_with("test_") {
            continue;
        }
        // Skip #[test] fns: attribute in the preceding ~120 bytes.
        let pre = &text[at.saturating_sub(160)..at];
        let pre = pre.rsplit(['}', ';']).next().unwrap_or(pre);
        if pre.contains("#[test]") || pre.contains("#[tokio::test") {
            continue;
        }
        let mut i = skip_ws(text, after_name);
        if i < text.len() && text.as_bytes()[i] == b'<' {
            match balanced(text, i) {
                Some((_, end)) => i = skip_ws(text, end),
                None => continue,
            }
        }
        if i >= text.len() || text.as_bytes()[i] != b'(' {
            continue;
        }
        let Some((params_inner, after_params)) = balanced(text, i) else {
            continue;
        };
        let tail = &text[after_params..(after_params + 300).min(text.len())];
        let ret = if let Some(stripped) = tail.trim_start().strip_prefix("->") {
            let end = stripped.find(['{', ';']).unwrap_or(stripped.len());
            let r = stripped[..end].trim();
            // Drop a trailing `where ...` clause.
            r.split(" where ").next().unwrap_or(r).trim().to_string()
        } else {
            "()".to_string()
        };
        let (body_ops, existing_asserts) = count_body_stats(text, after_params);
        out.push(FnSig {
            name,
            params: parse_params_rust(&params_inner),
            ret,
            line: line_of(text, at),
            lang: "rust",
            body_ops,
            existing_asserts,
        });
    }
    out
}

pub(super) fn parse_typed_params(inner: &str, lang: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for part in split_top_level(inner, ',') {
        let p = part.trim().trim_start_matches("...").trim();
        if p.is_empty() || p == "self" || p == "cls" {
            continue;
        }
        // Python: name: type = default | name = default. TS: name?: type = default.
        let (lhs, ty) = match p.split_once(':') {
            Some((n, t)) => {
                let t = t.split('=').next().unwrap_or(t).trim().to_string();
                (n.trim().trim_end_matches('?').to_string(), t)
            }
            None => {
                let n = p.split('=').next().unwrap_or(p).trim().to_string();
                (
                    n,
                    if lang == "python" {
                        "Any".into()
                    } else {
                        "unknown".into()
                    },
                )
            }
        };
        let name = if lhs
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
            && !lhs.is_empty()
        {
            lhs.trim_start_matches('*').to_string()
        } else {
            format!("arg{}", out.len())
        };
        out.push((name, ty));
    }
    out
}

pub(super) fn parse_ts_functions(text: &str) -> Vec<FnSig> {
    let mut out: Vec<FnSig> = Vec::new();
    // `function name(params): ret` (also async/export prefixed).
    let mut search = 0usize;
    while out.len() < MAX_FUNCTIONS {
        let Some(rel_i) = text[search..].find("function ") else {
            break;
        };
        let at = search + rel_i;
        search = at + 9;
        let name_start = skip_ws(text, at + 9);
        let Some((name, after_name)) = ident_at(text, name_start) else {
            continue;
        };
        let mut i = skip_ws(text, after_name);
        if i < text.len() && text.as_bytes()[i] == b'<' {
            match balanced(text, i) {
                Some((_, end)) => i = skip_ws(text, end),
                None => continue,
            }
        }
        if i >= text.len() || text.as_bytes()[i] != b'(' {
            continue;
        }
        let Some((inner, after)) = balanced(text, i) else {
            continue;
        };
        let tail = text[after..(after + 200).min(text.len())].trim_start();
        let ret = tail
            .strip_prefix(':')
            .map(|r| {
                r[..r.find(['{', ';', '=']).unwrap_or(r.len())]
                    .trim()
                    .to_string()
            })
            .unwrap_or_else(|| "unknown".into());
        let (body_ops, existing_asserts) = count_body_stats(text, after);
        out.push(FnSig {
            name,
            params: parse_typed_params(&inner, "ts"),
            ret,
            line: line_of(text, at),
            lang: "ts",
            body_ops,
            existing_asserts,
        });
    }
    // Arrow: `const name = (params): ret =>` / `const name = async (params) =>`.
    for (lineno, line) in text.lines().enumerate() {
        if out.len() >= MAX_FUNCTIONS {
            break;
        }
        let t = line.trim();
        let Some(rest) = ["const ", "let ", "var ", "export const ", "export let "]
            .iter()
            .find_map(|p| t.strip_prefix(p))
        else {
            continue;
        };
        let Some((name, after_name)) = ident_at(rest, 0) else {
            continue;
        };
        let Some(eq) = rest[after_name..].find('=') else {
            continue;
        };
        let rhs = rest[after_name + eq + 1..]
            .trim_start()
            .trim_start_matches("async ")
            .trim_start();
        if !rhs.starts_with('(') {
            continue;
        }
        let Some((inner, after)) = balanced(rhs, 0) else {
            continue;
        };
        let tail = rhs[after..].trim_start();
        if !tail.starts_with("=>") && !tail.starts_with(':') {
            continue;
        }
        let ret = tail
            .strip_prefix(':')
            .map(|r| r[..r.find("=>").unwrap_or(r.len())].trim().to_string())
            .unwrap_or_else(|| "unknown".into());
        if out.iter().any(|f| f.name == name && f.line == lineno + 1) {
            continue;
        }
        out.push(FnSig {
            name,
            params: parse_typed_params(&inner, "ts"),
            ret,
            line: lineno + 1,
            lang: "ts",
            body_ops: line.matches(['+', '-', '*', '/']).count(),
            existing_asserts: 0,
        });
    }
    out.sort_by_key(|f| f.line);
    out
}

pub(super) fn parse_python_functions(text: &str) -> Vec<FnSig> {
    let mut out = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0usize;
    while i < lines.len() && out.len() < MAX_FUNCTIONS {
        let t = lines[i].trim_start();
        let rest = t
            .strip_prefix("async def ")
            .or_else(|| t.strip_prefix("def "));
        let Some(rest) = rest else {
            i += 1;
            continue;
        };
        let Some((name, after_name)) = ident_at(rest, 0) else {
            i += 1;
            continue;
        };
        if name.starts_with("test_") {
            i += 1;
            continue;
        }
        // Join up to 6 lines until parens balance.
        let mut joined = rest[after_name..].to_string();
        let mut j = i;
        while !joined.contains(')') && j + 1 < lines.len() && j < i + 6 {
            j += 1;
            joined.push(' ');
            joined.push_str(lines[j].trim());
        }
        let joined = joined.trim_start();
        if !joined.starts_with('(') {
            i += 1;
            continue;
        }
        let Some((inner, after)) = balanced(joined, 0) else {
            i += 1;
            continue;
        };
        let tail = joined[after..].trim();
        let ret = tail
            .strip_prefix("->")
            .map(|r| r.trim_end_matches(':').trim().to_string())
            .unwrap_or_else(|| "Any".into());
        out.push(FnSig {
            name,
            params: parse_typed_params(&inner, "python"),
            ret,
            line: i + 1,
            lang: "python",
            body_ops: 0,
            existing_asserts: 0,
        });
        i = j + 1;
    }
    out
}

pub(super) fn detect_lang(path: Option<&Path>, text: &str) -> &'static str {
    match path.map(ext_of).as_deref() {
        Some("rs") => return "rust",
        Some("ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs") => return "ts",
        Some("py") => return "python",
        _ => {}
    }
    let rust = text.matches("fn ").count() + text.matches("let mut").count();
    let py = text.matches("\ndef ").count() + usize::from(text.starts_with("def "));
    let ts = text.matches("function ").count() + text.matches("=>").count();
    if py >= rust && py >= ts && py > 0 {
        "python"
    } else if ts > rust {
        "ts"
    } else {
        "rust"
    }
}

pub(super) fn parse_functions(text: &str, lang: &str) -> Vec<FnSig> {
    match lang {
        "ts" => parse_ts_functions(text),
        "python" => parse_python_functions(text),
        _ => parse_rust_functions(text),
    }
}

/// Edge / boundary values for a parameter type, as display literals.
pub(super) fn edge_values(ty: &str) -> Vec<String> {
    let t = ty.to_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| t.contains(n));
    if has(&["bool"]) {
        vec!["true".into(), "false".into()]
    } else if has(&["option", "optional", "maybe"]) {
        vec!["None".into(), "Some(<edge>)".into()]
    } else if has(&["result"]) {
        vec!["Ok(<edge>)".into(), "Err(<edge>)".into()]
    } else if has(&["hashmap", "btreemap", "dict", "map<", "record<"]) {
        vec!["{}".into(), "{one entry}".into(), "{duplicate keys}".into()]
    } else if has(&["vec", "array", "slice", "list", "[]", "set<", "hashset"]) {
        vec![
            "[]".into(),
            "[one]".into(),
            "[many, with duplicates]".into(),
            "[already sorted] / [reverse sorted]".into(),
        ]
    } else if has(&["string", "str", "char", "text"]) {
        vec![
            "\"\"".into(),
            "\"a\"".into(),
            "\"  whitespace\\n\\t\"".into(),
            "\"héllo 🦀 unicode\"".into(),
            "\"x\" * 10_000 (long)".into(),
        ]
    } else if has(&["path", "pathbuf"]) {
        vec![
            "\"\"".into(),
            "\".\"".into(),
            "\"missing/../escape\"".into(),
            "\"a/b/c.txt\"".into(),
        ]
    } else if has(&["f32", "f64", "float", "double"]) {
        vec![
            "0.0".into(),
            "-0.0".into(),
            "f64::NAN".into(),
            "f64::INFINITY".into(),
            "1e-300 (subnormal-ish)".into(),
        ]
    } else if has(&["u8", "u16", "u32", "u64", "u128", "usize", "uint"]) {
        vec!["0".into(), "1".into(), "MAX".into(), "MAX - 1".into()]
    } else if has(&[
        "i8", "i16", "i32", "i64", "i128", "isize", "int", "number", "long",
    ]) {
        vec![
            "0".into(),
            "1".into(),
            "-1".into(),
            "MAX".into(),
            "MIN".into(),
        ]
    } else if has(&["date", "time", "duration"]) {
        vec![
            "epoch/zero".into(),
            "far future".into(),
            "invalid/negative".into(),
        ]
    } else {
        vec![
            "default/empty".into(),
            "typical value".into(),
            "extreme value".into(),
        ]
    }
}

/// Heuristic mutation score: how much of the estimated mutant space the
/// generated assertion set plausibly kills. Not a real mutation run.
pub(super) fn mutation_score(sig: &FnSig, generated_tests: usize, assertion_sites: usize) -> u32 {
    let distinct_types: BTreeSet<&str> = sig.params.iter().map(|(_, t)| t.as_str()).collect();
    let edge_breadth: usize = sig.params.iter().map(|(_, t)| edge_values(t).len()).sum();
    let mut score = 20u32;
    score += (generated_tests as u32 * 8).min(32);
    score += (assertion_sites as u32 * 4).min(24);
    score += (distinct_types.len() as u32 * 4).min(12);
    score += (edge_breadth as u32).min(12);
    if sig.params.is_empty() {
        score = score.min(45); // nothing to vary: mutants hide easily
    }
    if sig.body_ops > 40 {
        score = score.saturating_sub(10); // large body, same tests cover less
    }
    score.min(95)
}

pub(super) fn render_generated_tests(sigs: &[FnSig], source_label: &str) -> String {
    let mut s = String::new();
    s.push_str("// Generated by term-ed ludicrous test_synthesizer — skeletons, not source.\n");
    s.push_str(&format!("// Source: {source_label}\n"));
    s.push_str("// Fill each TODO oracle with the real expected value, then move the\n");
    s.push_str("// tests next to the code under test. Calls are commented so this file\n");
    s.push_str("// stays syntactically valid standalone (`rustc --test`).\n\n");
    for sig in sigs {
        let base = sanitize_ident(&sig.name);
        let params_disp = sig
            .params
            .iter()
            .map(|(n, t)| format!("{n}: {t}"))
            .collect::<Vec<_>>()
            .join(", ");
        s.push_str(&format!(
            "// {}:{} {}({}) -> {}  [{}]\n",
            source_label, sig.line, sig.name, params_disp, sig.ret, sig.lang
        ));
        // 1) edge cases: one case row per edge index, cycling per-param values.
        let edges: Vec<Vec<String>> = sig.params.iter().map(|(_, t)| edge_values(t)).collect();
        let case_count = edges.iter().map(|e| e.len()).max().unwrap_or(1).clamp(1, 6);
        s.push_str("#[test]\n");
        s.push_str(&format!("fn {base}_edge_cases() {{\n"));
        if sig.params.is_empty() {
            s.push_str(&format!("    // let got = {}();\n", sig.name));
            s.push_str("    // TODO oracle: assert_eq!(got, <expected>);\n");
        } else {
            for case in 0..case_count {
                let args: Vec<String> = edges.iter().map(|e| e[case % e.len()].clone()).collect();
                s.push_str(&format!(
                    "    // case {case}: let got = {}({}); assert_eq!(got, <expected>); // TODO oracle\n",
                    sig.name,
                    args.join(", ")
                ));
            }
        }
        s.push_str(&format!(
            "    assert!({case_count} > 0, \"edge table for {} is non-empty\");\n}}\n\n",
            sig.name
        ));
        // 2) determinism / property skeleton.
        s.push_str("#[test]\n");
        s.push_str(&format!("fn {base}_property_deterministic() {{\n"));
        s.push_str("    // Property: same input twice => same output (drop if intentionally\n");
        s.push_str("    // stateful/random; then assert the invariant that does hold, e.g.\n");
        match sig.ret.to_lowercase().as_str() {
            r if r.contains("option") => {
                s.push_str("    //   result.is_none() || <predicate on Some value>.\n")
            }
            r if r.contains("result") => s.push_str(
                "    //   Ok values satisfy <postcondition>; Err is the documented kind.\n",
            ),
            r if r.contains("vec") || r.contains("list") || r.contains("array") => {
                s.push_str("    //   output length / sortedness / no-duplicates invariant.\n")
            }
            r if r.contains("bool") => s.push_str(
                "    //   complement input flips or preserves the result as documented.\n",
            ),
            _ => s.push_str("    //   output stays in the documented range / round-trips.\n"),
        }
        s.push_str(&format!(
            "    // let a = {}(<typical>); let b = {}(<typical>); assert_eq!(a, b);\n",
            sig.name, sig.name
        ));
        s.push_str(
            "    assert!(true, \"TODO: replace with the property assertion above\");\n}\n\n",
        );
        // 3) deterministic fuzz-ish no-panic skeleton (seeded LCG, no deps).
        s.push_str("#[test]\n");
        s.push_str(&format!("fn {base}_fuzz_no_panic() {{\n"));
        s.push_str("    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;\n");
        s.push_str("    for _ in 0..256 {\n");
        s.push_str("        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);\n");
        s.push_str("        let _bits = seed >> 33;\n");
        s.push_str(&format!(
            "        // TODO: derive {} args from _bits (mod ranges / byte slices) and call it;\n",
            sig.name
        ));
        s.push_str(
            "        // the assertion is: returns (Ok/Err/None all fine), never panics/hangs.\n",
        );
        s.push_str("    }\n}\n\n");
    }
    s
}

/// 12 · Parse signatures from the active file (Rust/TS/Python), generate
/// property/fuzz/edge skeletons under `.termed/ludicrous/generated_tests.rs`,
/// and score them with a mutation-kill heuristic.
pub fn test_synthesizer(
    root: &Path,
    input: &str,
    active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let (text, label, lang) = match active {
        Some((path, text)) if !text.trim().is_empty() => (
            text.to_string(),
            rel(root, path),
            detect_lang(Some(path), text),
        ),
        _ if input.contains("fn ") || input.contains("def ") || input.contains("function ") => (
            input.to_string(),
            "<input>".to_string(),
            detect_lang(None, input),
        ),
        _ => {
            row(
                &mut rows,
                "12 · Test synthesizer — no active file",
                "open a Rust/TS/Python file (or paste signatures as input) and re-run",
            );
            return rows;
        }
    };
    let sigs = parse_functions(&text, lang);
    if sigs.is_empty() {
        row(
            &mut rows,
            format!("12 · Test synthesizer — no functions found in {label}"),
            format!("parsed as {lang}; looked for fn/function/def signatures (test fns skipped)"),
        );
        return rows;
    }
    let content = render_generated_tests(&sigs, &label);
    let written = write_ludicrous(root, "generated_tests.rs", &content);
    let tests_per_fn = 3usize; // edge + property + fuzz
    let total_tests = sigs.len() * tests_per_fn;
    row(
        &mut rows,
        format!(
            "12 · Test synthesizer — {} function(s), {} tests ({})",
            sigs.len(),
            total_tests,
            lang
        ),
        match &written {
            Some(p) => format!(
                "skeletons written to {} (not into the source tree); fill TODO oracles",
                rel(root, p)
            ),
            None => "could not write .termed/ludicrous/generated_tests.rs".to_string(),
        },
    );
    for sig in &sigs {
        let assertion_sites = tests_per_fn * 2 + sig.existing_asserts;
        let score = mutation_score(sig, tests_per_fn, assertion_sites);
        let params_disp = sig
            .params
            .iter()
            .map(|(n, t)| format!("{n}: {t}"))
            .collect::<Vec<_>>()
            .join(", ");
        let edge_hint = sig
            .params
            .iter()
            .map(|(n, t)| format!("{n}∈{{{}}}", edge_values(t).join(", ")))
            .collect::<Vec<_>>()
            .join("; ");
        row(
            &mut rows,
            format!(
                "{}({}) -> {} — {} tests · line {}",
                sig.name, params_disp, sig.ret, tests_per_fn, sig.line
            ),
            format!(
                "mutation score {score}/100 (~{} mutant sites in body, {} assertion sites incl. {} existing); edges: {}",
                sig.body_ops,
                assertion_sites,
                sig.existing_asserts,
                if edge_hint.is_empty() {
                    "no params — vary state/fixtures instead".to_string()
                } else {
                    edge_hint
                }
            ),
        );
    }
    row(
        &mut rows,
        "Mutation check is a heuristic, not a run",
        "score = test count + assertion sites + type/edge breadth vs body operator count; run cargo-mutants / Stryker / mutmut for real kills",
    );
    rows
}


#[cfg(test)]
mod tests {
    use super::super::*;

    // ---- 12 test synthesizer ----

    #[test]
    fn parses_rust_signatures_and_skips_tests() {
        let src = "pub fn add(a: i32, b: i32) -> i32 { a + b }\n\
                   async fn fetch(url: &str, retries: u32) -> Result<String, Error> { todo!() }\n\
                   #[test]\nfn test_add() {}\n\
                   fn plain() {}\n";
        let sigs = parse_rust_functions(src);
        let names: Vec<&str> = sigs.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["add", "fetch", "plain"]);
        assert_eq!(sigs[0].params.len(), 2);
        assert_eq!(sigs[0].ret, "i32");
        assert!(sigs[1].ret.starts_with("Result<"));
        assert_eq!(sigs[2].ret, "()");
    }

    #[test]
    fn parses_ts_and_python_signatures() {
        let ts = "export function greet(name: string, loud?: boolean): string { return name; }\n\
                  const double = (n: number): number => n * 2;\n";
        let sigs = parse_ts_functions(ts);
        assert_eq!(sigs.len(), 2);
        assert_eq!(sigs[0].params[0], ("name".into(), "string".into()));
        assert_eq!(sigs[1].name, "double");

        let py = "def area(w: float, h: float = 1.0) -> float:\n    return w * h\n\n\
                  async def load(path):\n    pass\n";
        let sigs = parse_python_functions(py);
        assert_eq!(sigs.len(), 2);
        assert_eq!(sigs[0].ret, "float");
        assert_eq!(sigs[1].params[0].0, "path");
    }

    #[test]
    fn edge_values_are_type_aware() {
        assert!(edge_values("u32").contains(&"0".to_string()));
        assert!(!edge_values("u32").iter().any(|v| v == "-1"));
        assert!(edge_values("i64").iter().any(|v| v == "-1"));
        assert!(edge_values("bool").contains(&"false".to_string()));
        assert!(edge_values("&str").iter().any(|v| v.contains("unicode")));
        assert!(edge_values("Vec<i32>").iter().any(|v| v == "[]"));
        assert!(edge_values("Option<String>").iter().any(|v| v == "None"));
    }

    #[test]
    fn synthesizer_writes_only_under_ludicrous() {
        let root = temp_root("synth");
        let src_path = root.join("lib.rs");
        let src = "pub fn clamp(x: i32, lo: i32, hi: i32) -> i32 { x.max(lo).min(hi) }\n";
        fs::write(&src_path, src).unwrap();
        let rows = test_synthesizer(&root, "", Some((&src_path, src)));
        assert!(
            rows.iter()
                .any(|(t, _)| t.contains("clamp") && t.contains("3 tests")),
            "{rows:?}"
        );
        let generated = root.join(".termed/ludicrous/generated_tests.rs");
        let content = fs::read_to_string(&generated).unwrap();
        assert!(content.contains("clamp_edge_cases"));
        assert!(content.contains("clamp_fuzz_no_panic"));
        assert_eq!(
            fs::read_to_string(&src_path).unwrap(),
            src,
            "source untouched"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn synthesizer_without_active_file_explains() {
        let root = temp_root("synth-none");
        let rows = test_synthesizer(&root, "", None);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].0.contains("no active file"));
        let _ = fs::remove_dir_all(&root);
    }

}
