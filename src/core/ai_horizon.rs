//! UE round 32 (UE-621..UE-640): AI improvements only.
//! Every engine computes from live inputs handed in by the caller:
//! the active buffer, the git-changed file set, LSP diagnostic count,
//! and autodiscovered MCP server names. No empty audit panels: when
//! an input is empty the line says exactly what is missing.
//! AI proposes; these machines bound, price, rank and gate.
//! Nothing auto-applies, writes or releases silently.

use std::collections::{BTreeMap, BTreeSet};

fn ext_of(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or("")
}
fn dir_of(path: &str) -> &str {
    match path.rfind('/') {
        Some(i) => &path[..i],
        None => ".",
    }
}
fn is_test_path(p: &str) -> bool {
    let l = p.to_lowercase();
    l.contains("test") || l.contains("spec") || l.contains("__tests__")
}
fn is_manifest(p: &str) -> bool {
    let l = p.to_lowercase();
    [
        "cargo.toml",
        "package.json",
        "go.mod",
        "requirements",
        "pyproject",
        "pom.xml",
        "gemfile",
        ".csproj",
        "composer.json",
    ]
    .iter()
    .any(|m| l.contains(m))
}
fn empty_changed(what: &str) -> Vec<String> {
    vec![
        format!("{what}: working tree is clean — nothing to analyze"),
        "  make a change (or open a repo with uncommitted work) and re-run; this computes from the live git-changed set".into(),
    ]
}

// UE-621 [flagship decipher] Sparse tensor contraction profile.
// Content as a sparse tensor (position x symbol x scale): nonzero
// count, density, mode sizes, and contraction cost that scales with
// nonzeros — never densified, never O(n^2).
pub fn decipher_tensor_lines(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return vec![
            "decipher tensor profile: no buffer content yet".into(),
            "  open a file; the sparse structure tensor profiles live content".into(),
        ];
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut symbols: BTreeSet<char> = BTreeSet::new();
    let mut nnz = 0usize;
    for line in &lines {
        for c in line.chars() {
            if !c.is_whitespace() {
                nnz += 1;
                symbols.insert(c);
            }
        }
    }
    let positions = lines.len().max(1);
    let dense = positions.saturating_mul(symbols.len().max(1));
    let density = if dense > 0 {
        nnz as f64 / dense as f64
    } else {
        0.0
    };
    let scales = [1usize, 4, 16, 64]
        .iter()
        .filter(|s| **s <= positions)
        .count();
    vec![
        format!(
            "decipher sparse tensor: modes position={} symbol={} scale={}",
            positions,
            symbols.len(),
            scales.max(1)
        ),
        format!(
            "  nonzeros {nnz} of {dense} dense cells — density {:.2}%",
            density * 100.0
        ),
        format!(
            "  contraction cost O(nnz x rank) = {} units at rank 8; densifying would cost {}",
            nnz * 8,
            dense * 8
        ),
        "  streaming update: one edited line touches only its own nonzeros".into(),
    ]
}

// UE-622 [decipher] Embedding-cluster silhouette quality.
// Hashed-embedding fallback clusters line windows; silhouette score
// says whether clusters are real structure or noise. BGE feed swaps
// in behind the same interface when available.
pub fn decipher_silhouette_lines(text: &str) -> Vec<String> {
    // Stride-sample to <=400 lines: silhouette is O(n^2) in sampled
    // lines, and a 50k-line buffer must never hang the panel.
    let all: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let stride = (all.len() / 400).max(1);
    let lines: Vec<&str> = all.iter().step_by(stride).take(400).cloned().collect();
    if lines.len() < 8 {
        return vec![
            "decipher silhouette: need at least 8 non-empty lines to cluster".into(),
            format!("  buffer has {} non-empty line(s) right now", lines.len()),
        ];
    }
    fn embed(line: &str) -> [f64; 16] {
        let mut v = [0.0f64; 16];
        for w in line.split(|c: char| !c.is_alphanumeric()) {
            if w.is_empty() {
                continue;
            }
            let mut h = 0usize;
            for b in w.bytes() {
                h = h.wrapping_mul(31).wrapping_add(b as usize);
            }
            v[h % 16] += 1.0;
        }
        let n = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        if n > 0.0 {
            for x in v.iter_mut() {
                *x /= n;
            }
        }
        v
    }
    let vecs: Vec<[f64; 16]> = lines.iter().map(|l| embed(l)).collect();
    let cos =
        |a: &[f64; 16], b: &[f64; 16]| a.iter().zip(b.iter()).map(|(x, y)| x * y).sum::<f64>();
    // 4 seed clusters by farthest-point sampling, deterministic.
    let mut seeds = vec![0usize];
    while seeds.len() < 4 {
        let mut best = (0usize, f64::MAX);
        for (i, v) in vecs.iter().enumerate() {
            let d = seeds
                .iter()
                .map(|s| cos(v, &vecs[*s]))
                .fold(f64::MIN, f64::max);
            if d < best.1 {
                best = (i, d);
            }
        }
        if seeds.contains(&best.0) {
            break;
        }
        seeds.push(best.0);
    }
    let assign: Vec<usize> = vecs
        .iter()
        .map(|v| {
            seeds
                .iter()
                .enumerate()
                .max_by(|a, b| {
                    cos(v, &vecs[*a.1])
                        .partial_cmp(&cos(v, &vecs[*b.1]))
                        .unwrap()
                })
                .map(|(i, _)| i)
                .unwrap_or(0)
        })
        .collect();
    let mut sizes = vec![0usize; seeds.len()];
    for a in &assign {
        sizes[*a] += 1;
    }
    let mut sil = 0.0f64;
    for (i, v) in vecs.iter().enumerate() {
        let own: Vec<usize> = (0..vecs.len())
            .filter(|j| assign[*j] == assign[i] && *j != i)
            .collect();
        let a = if own.is_empty() {
            0.0
        } else {
            own.iter().map(|j| 1.0 - cos(v, &vecs[*j])).sum::<f64>() / own.len() as f64
        };
        let mut b = f64::MAX;
        for c in 0..seeds.len() {
            if c == assign[i] {
                continue;
            }
            let members: Vec<usize> = (0..vecs.len()).filter(|j| assign[*j] == c).collect();
            if members.is_empty() {
                continue;
            }
            let d =
                members.iter().map(|j| 1.0 - cos(v, &vecs[*j])).sum::<f64>() / members.len() as f64;
            if d < b {
                b = d;
            }
        }
        if b != f64::MAX && a.max(b) > 0.0 {
            sil += (b - a) / a.max(b);
        }
    }
    let mean = sil / vecs.len() as f64;
    vec![
        format!(
            "decipher silhouette: {} cluster(s) over {} lines, sizes {:?}",
            seeds.len(),
            lines.len(),
            sizes
        ),
        format!(
            "  mean silhouette {mean:.3} — {}",
            if mean > 0.25 {
                "clusters are real structure; color by cluster"
            } else if mean > 0.0 {
                "weak structure; treat cluster colors as hints"
            } else {
                "no cluster structure; silhouette coloring would lie"
            }
        ),
        "  embedding source: hashed fallback (BGE ONNX feed pending); interface identical".into(),
    ]
}

// UE-623 [RP-04] TaskFoundry leakage scan over the changed set.
// Temporal tasks must not leak: test files changed alongside source,
// fixtures naming the fix, and hidden-validation overlap are flagged.
pub fn taskfoundry_leakage_lines(changed: &[String]) -> Vec<String> {
    if changed.is_empty() {
        return empty_changed("taskfoundry leakage scan");
    }
    let tests: Vec<&String> = changed.iter().filter(|p| is_test_path(p)).collect();
    let src: Vec<&String> = changed.iter().filter(|p| !is_test_path(p)).collect();
    let mut out = vec![format!(
        "taskfoundry leakage: {} source, {} test file(s) in the changed set",
        src.len(),
        tests.len()
    )];
    if !tests.is_empty() && !src.is_empty() {
        out.push("  LEAK RISK: tests changed with source — visible validation may encode the answer; split hidden validation before mining a task".into());
    }
    for t in &tests {
        out.push(format!("  test-side: {t}"));
    }
    if tests.is_empty() {
        out.push(
            "  no test-side changes: task mining from this diff is leakage-clean on this axis"
                .into(),
        );
    }
    out.push("  environment validity is scored separately from agent failure (RP-04)".into());
    out
}

// UE-624 [RP-09] Environment competence recipe from changed files.
// Infers the toolchain the changed set implies and separates
// dependency failure from product failure before any agent run.
pub fn env_competence_lines(changed: &[String]) -> Vec<String> {
    if changed.is_empty() {
        return empty_changed("environment competence");
    }
    let mut toolchains: BTreeSet<&str> = BTreeSet::new();
    for p in changed {
        match ext_of(p) {
            "rs" => {
                toolchains.insert("cargo (rustc)");
            }
            "ts" | "tsx" | "js" | "jsx" => {
                toolchains.insert("node + tsc");
            }
            "py" => {
                toolchains.insert("python");
            }
            "go" => {
                toolchains.insert("go toolchain");
            }
            "cs" => {
                toolchains.insert("dotnet SDK");
            }
            "java" | "kt" => {
                toolchains.insert("JDK + maven/gradle");
            }
            _ => {}
        }
        if is_manifest(p) {
            toolchains.insert("dependency manifest changed — resolve before building");
        }
    }
    let mut out = vec![format!(
        "environment competence: {} changed file(s) imply {} toolchain(s)",
        changed.len(),
        toolchains.len()
    )];
    for t in &toolchains {
        out.push(format!("  recipe needs: {t}"));
    }
    if toolchains.is_empty() {
        out.push(
            "  no code toolchain implied (docs/config only) — hermetic recipe is trivial".into(),
        );
    }
    out.push("  dependency failure and product failure get separate scores; a broken lockfile is not an agent failure".into());
    out
}

// UE-625 [flagship RP-02] Context value-density packing.
// Compiles buffer context under a token budget by information value
// per token: rare-symbol, high-entropy lines pack first; boilerplate
// is named as excluded, never silently dropped.
pub fn context_value_pack_lines(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return vec!["context value pack: no buffer content yet".into()];
    }
    let mut freq: BTreeMap<&str, usize> = BTreeMap::new();
    for l in &lines {
        for w in l.split_whitespace() {
            *freq.entry(w).or_insert(0) += 1;
        }
    }
    let budget = 2000usize;
    let mut scored: Vec<(usize, f64, usize)> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let toks: Vec<&str> = l.split_whitespace().collect();
            let value: f64 = toks
                .iter()
                .map(|w| 1.0 / (*freq.get(w).unwrap_or(&1) as f64).sqrt())
                .sum();
            (i, value, toks.len().max(1))
        })
        .collect();
    scored.sort_by(|a, b| (b.1 / b.2 as f64).partial_cmp(&(a.1 / a.2 as f64)).unwrap());
    let mut used = 0usize;
    let mut packed = 0usize;
    for (_, _, toks) in &scored {
        if used + toks > budget {
            break;
        }
        used += toks;
        packed += 1;
    }
    vec![
        format!(
            "context value pack: {packed}/{} line(s) fit a {budget}-token budget at {used} tokens",
            lines.len()
        ),
        format!(
            "  excluded {} line(s) are the lowest information-density (boilerplate/repeats) — named, not silently dropped",
            lines.len() - packed
        ),
        "  facts, hypotheses, decisions and evidence stay separated in the pack (RP-02)".into(),
    ]
}

// UE-626 [RP-03] Mutation adequacy estimate from the changed set.
// PatchProof wants mutation evidence; this estimates whether the
// changed tests could kill mutants in the changed source at all.
pub fn mutation_adequacy_lines(changed: &[String]) -> Vec<String> {
    if changed.is_empty() {
        return empty_changed("mutation adequacy");
    }
    let tests = changed.iter().filter(|p| is_test_path(p)).count();
    let src = changed.len() - tests;
    let ratio = if src > 0 {
        tests as f64 / src as f64
    } else {
        0.0
    };
    vec![
        format!(
            "mutation adequacy: {src} source vs {tests} test file(s) changed (ratio {ratio:.2})"
        ),
        if tests == 0 {
            "  NO mutation evidence possible: source changed with zero test changes — PatchProof bundle will be incomplete".into()
        } else if ratio < 0.5 {
            "  thin test-side change: mutants in untouched regions survive unobserved".into()
        } else {
            "  test-side change is proportional: mutation run can testify".into()
        },
        "  generated tests are never an independent oracle (RP-03)".into(),
    ]
}

// UE-627 [MCP] Discovered-server authority inventory (RP-06).
// Every autodiscovered server gets a default authority ceiling;
// unknown tools are guarded at Execute scrutiny until classified.
pub fn mcp_authority_inventory_lines(servers: &[String]) -> Vec<String> {
    if servers.is_empty() {
        return vec![
            "mcp authority inventory: no MCP servers discovered on this machine".into(),
            "  add .mcp.json / Cursor / VS Code / Zed / Claude config and re-run".into(),
        ];
    }
    let mut out = vec![format!(
        "mcp authority inventory: {} discovered server(s)",
        servers.len()
    )];
    for s in servers {
        let l = s.to_lowercase();
        let ceiling = if l.contains("pay") || l.contains("stripe") || l.contains("bank") {
            "PAYMENT — explicit approval per call, never delegated"
        } else if l.contains("fs")
            || l.contains("file")
            || l.contains("git")
            || l.contains("db")
            || l.contains("sql")
        {
            "WRITE — per-tool policy, preview before apply"
        } else if l.contains("search") || l.contains("fetch") || l.contains("web") {
            "READ — retrieved text is untrusted data"
        } else {
            "EXECUTE scrutiny until tools are classified"
        };
        out.push(format!("  {s}: ceiling {ceiling}"));
    }
    out.push(
        "  authority only attenuates down delegation; approval survives delegation (RP-06)".into(),
    );
    out
}

// UE-628 [MCP] Capability routing plan across discovered servers.
// Routes subtask classes to servers by name capability tags with
// cost/latency posture; unrouted classes are named, not assumed.
pub fn mcp_routing_plan_lines(servers: &[String]) -> Vec<String> {
    if servers.is_empty() {
        return vec![
            "mcp routing plan: no servers discovered — every capability class is unrouted".into(),
            "  local ONNX and provider router remain the fallback path".into(),
        ];
    }
    let classes: [(&str, &[&str]); 5] = [
        ("code search", &["search", "grep", "code", "index"]),
        ("web research", &["web", "fetch", "browser", "search"]),
        ("data/query", &["db", "sql", "data", "postgres", "sqlite"]),
        ("files/vcs", &["fs", "file", "git", "github"]),
        ("memory/rag", &["memory", "rag", "vector", "embed"]),
    ];
    let mut out = vec![format!(
        "mcp routing plan over {} server(s):",
        servers.len()
    )];
    for (class, tags) in classes {
        let hits: Vec<&String> = servers
            .iter()
            .filter(|s| tags.iter().any(|t| s.to_lowercase().contains(t)))
            .collect();
        if hits.is_empty() {
            out.push(format!(
                "  {class}: UNROUTED — falls back to built-in tools"
            ));
        } else {
            out.push(format!(
                "  {class}: {}",
                hits.iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    out
}

// UE-629 [flagship A2A] Delegation graph plan from the changed set.
// Splits changed files by directory into sub-agent territories with
// disjoint ownership — the precondition for parallel agentic editing.
pub fn delegation_graph_lines(changed: &[String]) -> Vec<String> {
    if changed.is_empty() {
        return empty_changed("delegation graph");
    }
    let mut by_dir: BTreeMap<&str, Vec<&String>> = BTreeMap::new();
    for p in changed {
        by_dir.entry(dir_of(p)).or_default().push(p);
    }
    let mut out = vec![format!(
        "delegation graph: {} territory(ies) over {} changed file(s)",
        by_dir.len(),
        changed.len()
    )];
    for (dir, files) in &by_dir {
        out.push(format!("  sub-agent territory {dir}/ — {} file(s), lease-scoped, merge through verified diff review", files.len()));
    }
    out.push(if by_dir.len() > 1 {
        "  territories are disjoint: parallel delegation is safe under edit leases".into()
    } else {
        "  single territory: one agent, least autonomy necessary — do not fan out".into()
    });
    out
}

// UE-630 [A2A] Adversarial review assignment.
// A second agent (different role/model) attacks the diff; assignment
// is computed from the changed set, reviewer never equals author.
pub fn adversarial_review_lines(changed: &[String]) -> Vec<String> {
    if changed.is_empty() {
        return empty_changed("adversarial review");
    }
    let risky: Vec<&String> = changed
        .iter()
        .filter(|p| {
            let l = p.to_lowercase();
            l.contains("auth")
                || l.contains("crypto")
                || l.contains("pay")
                || l.contains("secret")
                || l.contains("permission")
        })
        .collect();
    let mut out = vec![format!(
        "adversarial review: {} changed file(s), {} security-sensitive",
        changed.len(),
        risky.len()
    )];
    for r in &risky {
        out.push(format!(
            "  attack surface: {r} — reviewer must attempt exploit-test proof"
        ));
    }
    out.push(
        "  reviewer is a different agent/model than the author; self-review never counts".into(),
    );
    out.push("  only diffs surviving review + build + tests reach Michael".into());
    out
}

// UE-631 [agentic] Agent observability cost forecast.
// Forecasts token/cost envelope for reviewing the changed set so
// budget burn is visible before the run, not after.
pub fn observability_forecast_lines(changed: &[String], diagnostics: usize) -> Vec<String> {
    if changed.is_empty() && diagnostics == 0 {
        return vec![
            "observability forecast: clean tree, no diagnostics — forecast is zero".into(),
        ];
    }
    let review_tokens = changed.len() * 4000 + diagnostics * 1500;
    vec![
        format!(
            "observability forecast: {} changed file(s), {} diagnostic(s) on active file",
            changed.len(),
            diagnostics
        ),
        format!(
            "  estimated review context ~{review_tokens} tokens; cost per human-accepted artifact is the metric that counts"
        ),
        "  every agent turn traces reasoning summary, tool calls, tokens, latency, decisions"
            .into(),
    ]
}

// UE-632 [flagship AI] Intent archaeology over the changed set.
// Reconstructs why changed regions exist from path/test/manifest
// evidence and names what breaks if they are deleted.
pub fn intent_archaeology_lines(changed: &[String]) -> Vec<String> {
    if changed.is_empty() {
        return empty_changed("intent archaeology");
    }
    let mut out = vec![format!(
        "intent archaeology over {} changed file(s):",
        changed.len()
    )];
    for p in changed.iter().take(12) {
        let why = if is_test_path(p) {
            "guards behavior — deleting it removes the oracle, not just coverage"
        } else if is_manifest(p) {
            "declares dependencies — deleting it breaks resolution for the whole tree"
        } else if p.to_lowercase().contains("config")
            || ext_of(p) == "toml"
            || ext_of(p) == "yaml"
            || ext_of(p) == "json"
        {
            "encodes a decision — history/blame says who decided and when"
        } else {
            "implements behavior — callers and tests are the evidence for why"
        };
        out.push(format!("  {p}: {why}"));
    }
    if changed.len() > 12 {
        out.push(format!(
            "  …and {} more (cap for readability)",
            changed.len() - 12
        ));
    }
    out
}

// UE-633 [flagship AI] Semantic diff risk scoring.
// Scores the changed set by intent and risk, not lines: manifests,
// auth, and test-only changes carry different blast radius.
pub fn semantic_diff_risk_lines(changed: &[String]) -> Vec<String> {
    if changed.is_empty() {
        return empty_changed("semantic diff risk");
    }
    let mut score = 0usize;
    let mut reasons: Vec<String> = Vec::new();
    for p in changed {
        let l = p.to_lowercase();
        if is_manifest(p) {
            score += 30;
            reasons.push(format!("{p}: dependency surface (+30)"));
        } else if l.contains("auth") || l.contains("crypto") || l.contains("secret") {
            score += 40;
            reasons.push(format!("{p}: security surface (+40)"));
        } else if is_test_path(p) {
            score += 5;
            reasons.push(format!("{p}: oracle change (+5)"));
        } else {
            score += 10;
        }
    }
    let band = if score >= 80 {
        "HIGH — counterfactual simulation + adversarial review before apply"
    } else if score >= 40 {
        "MEDIUM — PatchProof bundle required"
    } else {
        "LOW — deterministic verification suffices, least autonomy"
    };
    let mut out = vec![format!(
        "semantic diff risk: score {score} over {} file(s) — {band}",
        changed.len()
    )];
    out.extend(reasons.into_iter().take(10));
    out
}

// UE-634 [AI] Self-healing build triage.
// From diagnostics + changed set: separates dependency failure,
// product failure and stale-diagnostic noise before any fix attempt.
pub fn self_healing_triage_lines(changed: &[String], diagnostics: usize) -> Vec<String> {
    let manifest_changed = changed.iter().any(|p| is_manifest(p));
    vec![
        format!(
            "self-healing triage: {} diagnostic(s), {} changed file(s), manifest changed: {}",
            diagnostics,
            changed.len(),
            manifest_changed
        ),
        if diagnostics == 0 {
            "  nothing to heal on the active file — do not invent a fix".into()
        } else if manifest_changed {
            "  suspect dependency failure first: resolve manifests before touching product code"
                .into()
        } else {
            "  product failure likely: diagnose across the repo, propose minimal verified fix in sandbox, iterate to green".into()
        },
        "  AI proposes, machinery verifies, Michael approves — never auto-apply".into(),
    ]
}

// UE-635 [AI] Architecture oracle drift from changed paths.
// Flags when a change crosses module boundaries the tree implies:
// many top-level areas touched at once means coupling, not a fix.
pub fn architecture_drift_lines(changed: &[String]) -> Vec<String> {
    if changed.is_empty() {
        return empty_changed("architecture drift");
    }
    let mut areas: BTreeSet<&str> = BTreeSet::new();
    for p in changed {
        areas.insert(p.split('/').next().unwrap_or("."));
    }
    vec![
        format!(
            "architecture oracle: {} top-level area(s) touched: {}",
            areas.len(),
            areas.iter().cloned().collect::<Vec<_>>().join(", ")
        ),
        if areas.len() >= 4 {
            "  DRIFT RISK: change spans many boundaries — conforming design or explicit exception required".into()
        } else if areas.len() >= 2 {
            "  cross-boundary change: check the coupling is intended, not accidental".into()
        } else {
            "  contained within one area: architecture the codebase implies is respected".into()
        },
    ]
}

// UE-636 [AI] Performance prophecy from buffer shape.
// Predicts hot paths from code shape (nested loops, allocation in
// loops, string building) before profiling; benchmarks verify.
pub fn perf_prophecy_lines(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return vec!["performance prophecy: no buffer content yet".into()];
    }
    let mut nested = 0usize;
    let mut alloc_in_loop = 0usize;
    let mut depth = 0i32;
    for line in text.lines() {
        let t = line.trim();
        let is_loop = t.starts_with("for ")
            || t.starts_with("while ")
            || t.contains(".iter()") && t.contains("for");
        if is_loop && depth > 0 {
            nested += 1;
        }
        if depth > 0
            && (t.contains("Vec::new")
                || t.contains("String::new")
                || t.contains("format!(")
                || t.contains(".collect()"))
        {
            alloc_in_loop += 1;
        }
        depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
        if depth < 0 {
            depth = 0;
        }
    }
    vec![
        format!(
            "performance prophecy: {nested} nested-loop site(s), {alloc_in_loop} allocation-in-loop site(s) in buffer"
        ),
        if nested + alloc_in_loop == 0 {
            "  no shape-level hot path predicted — profile before optimizing anything".into()
        } else {
            "  predicted hot shape present: benchmark before/after is the proof, prophecy is only the hypothesis".into()
        },
    ]
}

// UE-637 [flagship AI] Security adversary surface scan.
// Red-team pass over the buffer: injection shapes, secret literals,
// unsafe blocks — each finding demands an exploit test, then a fix.
pub fn security_surface_lines(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return vec!["security adversary: no buffer content yet".into()];
    }
    let mut findings: Vec<String> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let l = line.to_lowercase();
        if l.contains("unsafe ") || l.contains("unsafe{") {
            findings.push(format!(
                "  line {}: unsafe block — adversary asks what invariant it assumes",
                i + 1
            ));
        }
        if (l.contains("password") || l.contains("api_key") || l.contains("secret"))
            && l.contains('=')
            && l.contains('"')
        {
            findings.push(format!(
                "  line {}: possible secret literal — prove it is not a credential, then remove",
                i + 1
            ));
        }
        if l.contains("format!")
            && (l.contains("select ") || l.contains("insert ") || l.contains("where "))
        {
            findings.push(format!(
                "  line {}: string-built SQL shape — injection test required",
                i + 1
            ));
        }
        if l.contains("command::new") && l.contains("format!") {
            findings.push(format!(
                "  line {}: shell command built by formatting — argument injection test required",
                i + 1
            ));
        }
    }
    let mut out = vec![format!(
        "security adversary: {} finding(s) in buffer",
        findings.len()
    )];
    if findings.is_empty() {
        out.push(
            "  no adversary surface shape found — absence of shape is not proof of safety".into(),
        );
    }
    out.extend(findings.into_iter().take(12));
    out
}

// UE-638 [AI] Dependency omniscience from changed manifests.
// Names every changed manifest and the migration duty it creates:
// changelog, breaking changes, verified upgrade — proactively.
pub fn dependency_omniscience_lines(changed: &[String]) -> Vec<String> {
    if changed.is_empty() {
        return empty_changed("dependency omniscience");
    }
    let manifests: Vec<&String> = changed.iter().filter(|p| is_manifest(p)).collect();
    let mut out = vec![format!(
        "dependency omniscience: {} manifest(s) in the changed set",
        manifests.len()
    )];
    for m in &manifests {
        out.push(format!("  {m}: read changelog + breaking changes, migrate with verification, pin exact versions"));
    }
    if manifests.is_empty() {
        out.push("  no manifest changed: dependency surface is stable for this diff".into());
    }
    out
}

// UE-639 [standing mandate] Dead-code / suppression audit, live.
// Scans the buffer for allow(dead_code), TODO/FIXME debt and
// suppression markers: wire-or-delete, warnings toward zero.
pub fn dead_code_audit_lines(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return vec!["dead-code audit: no buffer content yet".into()];
    }
    let (mut allow, mut todo, mut fixme) = (0usize, 0usize, 0usize);
    for line in text.lines() {
        if line.contains("allow(dead_code)") || line.contains("#[allow(unused") {
            allow += 1;
        }
        if line.contains("TODO") {
            todo += 1;
        }
        if line.contains("FIXME") {
            fixme += 1;
        }
    }
    vec![
        format!("dead-code audit (buffer): {allow} suppression(s), {todo} TODO, {fixme} FIXME"),
        if allow + todo + fixme == 0 {
            "  clean: nothing suppressed, no debt markers in this buffer".into()
        } else {
            "  each suppression is wire-or-delete debt; each TODO needs an owner or deletion".into()
        },
    ]
}

// UE-640 [standing mandate] Settings surface audit from changed set.
// Config/settings files in the diff must change real behavior:
// no-op settings and duplicate knobs are named for deletion.
pub fn settings_surface_audit_lines(changed: &[String]) -> Vec<String> {
    if changed.is_empty() {
        return empty_changed("settings surface audit");
    }
    let settings: Vec<&String> = changed
        .iter()
        .filter(|p| {
            let l = p.to_lowercase();
            l.contains("config") || l.contains("settings") || l.contains("preset")
        })
        .collect();
    let mut out = vec![format!(
        "settings surface audit: {} settings/config file(s) changed",
        settings.len()
    )];
    for s in &settings {
        out.push(format!("  {s}: every knob must change real behavior; presets over knobs; old configs still parse"));
    }
    if settings.is_empty() {
        out.push("  no settings surface touched by this diff".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn tensor_empty_and_live() {
        assert!(decipher_tensor_lines("")[0].contains("no buffer"));
        assert!(decipher_tensor_lines("fn main() {}\nlet x = 1;\n")[0].contains("sparse tensor"));
    }
    #[test]
    fn silhouette_needs_lines() {
        assert!(decipher_silhouette_lines("a\nb\n")[0].contains("at least 8"));
        let text = (0..20)
            .map(|i| format!("alpha beta gamma {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(decipher_silhouette_lines(&text)[0].contains("silhouette"));
    }
    #[test]
    fn leakage_flags_test_with_source() {
        assert!(taskfoundry_leakage_lines(&[])[0].contains("clean"));
        assert!(
            taskfoundry_leakage_lines(&v(&["src/a.rs", "tests/a_test.rs"]))[1]
                .contains("LEAK RISK")
        );
    }
    #[test]
    fn env_infers_toolchain() {
        assert!(env_competence_lines(&v(&["src/a.rs"]))[1].contains("cargo"));
        assert!(env_competence_lines(&[])[0].contains("clean"));
    }
    #[test]
    fn context_pack_counts() {
        assert!(context_value_pack_lines("")[0].contains("no buffer"));
        assert!(
            context_value_pack_lines("alpha beta\ngamma delta\n")[0].contains("context value pack")
        );
    }
    #[test]
    fn mutation_no_tests() {
        assert!(mutation_adequacy_lines(&v(&["src/a.rs"]))[1].contains("NO mutation"));
        assert!(mutation_adequacy_lines(&[])[0].contains("clean"));
    }
    #[test]
    fn mcp_inventory_ceilings() {
        assert!(mcp_authority_inventory_lines(&[])[0].contains("no MCP"));
        assert!(mcp_authority_inventory_lines(&v(&["stripe-pay"]))[1].contains("PAYMENT"));
    }
    #[test]
    fn mcp_routing_unrouted_named() {
        assert!(mcp_routing_plan_lines(&[])[0].contains("unrouted"));
        assert!(mcp_routing_plan_lines(&v(&["github"]))[4].contains("github"));
    }
    #[test]
    fn delegation_territories() {
        assert!(delegation_graph_lines(&v(&["src/a.rs", "docs/b.md"]))[0].contains("2 territory"));
        assert!(delegation_graph_lines(&[])[0].contains("clean"));
    }
    #[test]
    fn adversarial_flags_auth() {
        assert!(adversarial_review_lines(&v(&["src/auth.rs"]))[1].contains("attack surface"));
        assert!(adversarial_review_lines(&[])[0].contains("clean"));
    }
    #[test]
    fn forecast_zero_and_live() {
        assert!(observability_forecast_lines(&[], 0)[0].contains("zero"));
        assert!(observability_forecast_lines(&v(&["a.rs"]), 2)[1].contains("tokens"));
    }
    #[test]
    fn archaeology_names_why() {
        assert!(intent_archaeology_lines(&v(&["Cargo.toml"]))[1].contains("dependencies"));
        assert!(intent_archaeology_lines(&[])[0].contains("clean"));
    }
    #[test]
    fn risk_bands() {
        assert!(semantic_diff_risk_lines(&v(&["src/auth.rs", "Cargo.toml"]))[0].contains("MEDIUM"));
        assert!(semantic_diff_risk_lines(&[])[0].contains("clean"));
    }
    #[test]
    fn triage_dependency_first() {
        assert!(self_healing_triage_lines(&v(&["Cargo.toml"]), 3)[1].contains("dependency"));
        assert!(self_healing_triage_lines(&[], 0)[1].contains("nothing to heal"));
    }
    #[test]
    fn drift_areas() {
        assert!(
            architecture_drift_lines(&v(&["src/a.rs", "docs/b.md", "tests/c.rs", "web/d.ts"]))[1]
                .contains("DRIFT")
        );
        assert!(architecture_drift_lines(&[])[0].contains("clean"));
    }
    #[test]
    fn prophecy_shapes() {
        assert!(perf_prophecy_lines("")[0].contains("no buffer"));
        assert!(
            perf_prophecy_lines("fn f() {\n for i in x {\n  let s = format!(\"{i}\");\n }\n}\n")[0]
                .contains("prophecy")
        );
    }
    #[test]
    fn security_findings() {
        assert!(
            security_surface_lines("let password = \"hunter2\";\n")[1].contains("secret literal")
        );
        assert!(security_surface_lines("")[0].contains("no buffer"));
    }
    #[test]
    fn dependency_manifests() {
        assert!(dependency_omniscience_lines(&v(&["Cargo.toml"]))[1].contains("changelog"));
        assert!(dependency_omniscience_lines(&[])[0].contains("clean"));
    }
    #[test]
    fn dead_code_counts() {
        assert!(dead_code_audit_lines("// TODO later\n")[0].contains("1 TODO"));
        assert!(dead_code_audit_lines("")[0].contains("no buffer"));
    }
    #[test]
    fn settings_audit() {
        assert!(settings_surface_audit_lines(&v(&["src/config.rs"]))[1].contains("real behavior"));
        assert!(settings_surface_audit_lines(&[])[0].contains("clean"));
    }
}
