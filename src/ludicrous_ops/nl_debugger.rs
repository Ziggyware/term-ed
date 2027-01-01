//! 15. Natural-language debugger: symptom hypotheses, evidence, probes.
#[allow(unused_imports)]
use super::*;

// ============================================================ 15. NL debugger

pub(super) struct HypTemplate {
    pub(super) keywords: &'static [&'static str],
    pub(super) title: &'static str,
    pub(super) search_terms: &'static [&'static str],
    pub(super) test: &'static str,
}

pub(super) const HYPOTHESES: &[HypTemplate] = &[
    HypTemplate {
        keywords: &[
            "crash",
            "panic",
            "abort",
            "segfault",
            "unwrap",
            "exception",
            "stack overflow",
        ],
        title: "Unhandled failure path panics/aborts instead of recovering",
        search_terms: &["unwrap(", "expect(", "panic!", "unreachable!", "todo!"],
        test: "reproduce with the failing input; check the panic location/backtrace against these sites",
    },
    HypTemplate {
        keywords: &[
            "slow",
            "hang",
            "freeze",
            "frozen",
            "timeout",
            "stuck",
            "unresponsive",
            "lag",
        ],
        title: "Blocking work or an unbounded loop stalls the main path",
        search_terms: &[
            "sleep",
            "loop {",
            "while true",
            ".lock()",
            "recv()",
            "join()",
        ],
        test: "sample CPU/stack while hung; add timing probes around the suspect call",
    },
    HypTemplate {
        keywords: &["leak", "memory", "oom", "grows", "growth", "ram"],
        title: "Unbounded growth: cache/collection/queue never evicts or drains",
        search_terms: &["push(", "insert(", "collect()", "cache", "Vec::new"],
        test: "watch RSS over repeated operations; check whether the collection size returns to baseline",
    },
    HypTemplate {
        keywords: &[
            "blank",
            "invisible",
            "not showing",
            "doesn't render",
            "not render",
            "white screen",
            "black screen",
            "flicker",
            "garbled",
            "overlaps",
        ],
        title: "Render path draws with wrong theme/geometry or never redraws",
        search_terms: &["render", "draw", "theme", "color", "redraw", "invalidate"],
        test: "force a redraw/resize; inspect the style/geometry values actually used for the blank region",
    },
    HypTemplate {
        keywords: &[
            "wrong",
            "incorrect",
            "off by",
            "stale",
            "outdated",
            "not updating",
            "doesn't update",
        ],
        title: "Stale state: a cache/copy is read instead of the source of truth",
        search_terms: &["cache", "clone()", "snapshot", "refresh", "invalidate"],
        test: "change the source value and trace which copy the output reads; check invalidation points",
    },
    HypTemplate {
        keywords: &[
            "save",
            "load",
            "file",
            "disk",
            "persist",
            "lost",
            "disappeared",
            "corrupt",
        ],
        title: "Persistence path writes/reads a different location or partial data",
        search_terms: &["write", "read_to_string", "File::create", "rename", "flush"],
        test: "check the resolved path and file contents after the operation; look for write-without-flush/rename",
    },
    HypTemplate {
        keywords: &[
            "network",
            "connection",
            "connect",
            "request fails",
            "offline",
            "dns",
            "tls",
            "certificate",
        ],
        title: "Network call fails/times out and the error is swallowed or misreported",
        search_terms: &["connect", "timeout", "retry", "status", "map_err"],
        test: "log the raw error/status at the call site; retry the same request outside the app",
    },
    HypTemplate {
        keywords: &[
            "login",
            "auth",
            "token",
            "session",
            "permission",
            "unauthorized",
            "403",
            "401",
        ],
        title: "Credential/session state is expired, scoped wrong, or never refreshed",
        search_terms: &["token", "session", "auth", "expiry", "refresh"],
        test: "check token expiry/scope at failure time; force a fresh login and compare",
    },
    HypTemplate {
        keywords: &[
            "intermittent",
            "sometimes",
            "flaky",
            "random",
            "race",
            "occasionally",
        ],
        title: "Race/ordering: outcome depends on timing or iteration order",
        search_terms: &["spawn", "thread", "channel", "HashMap", "async", "lock()"],
        test: "run the repro in a loop (50×); add ordering probes — a race changes signature under logging",
    },
    HypTemplate {
        keywords: &["deadlock", "locks up", "both waiting"],
        title: "Lock ordering deadlock between two acquisition sites",
        search_terms: &["lock()", "Mutex", "RwLock", "guard"],
        test: "capture thread stacks while deadlocked; compare acquisition order at both sites",
    },
    HypTemplate {
        keywords: &[
            "encoding",
            "mojibake",
            "unicode",
            "utf",
            "characters broken",
            "emoji",
        ],
        title: "Encoding boundary mangles text (bytes vs chars, lossy conversion)",
        search_terms: &["from_utf8", "lossy", "as_bytes", "chars()", "encode"],
        test: "round-trip a known unicode string through the path and diff bytes at each hop",
    },
    HypTemplate {
        keywords: &[
            "scroll", "keyboard", "input", "typing", "cursor", "click", "focus",
        ],
        title: "Input routing/focus state sends events to the wrong handler",
        search_terms: &["focus", "key", "event", "scroll", "cursor"],
        test: "log received events + focused element; check whether the handler is registered/enabled",
    },
    HypTemplate {
        keywords: &["build", "compile", "linker", "won't build", "type error"],
        title: "Build breakage from a recent signature/dependency change",
        search_terms: &["TODO", "FIXME"],
        test: "build from clean; the first error is usually the real one — bisect recent commits",
    },
];

pub(super) const STOPWORDS: &[&str] = &[
    "the",
    "and",
    "when",
    "with",
    "this",
    "that",
    "then",
    "than",
    "from",
    "into",
    "after",
    "before",
    "while",
    "does",
    "doesnt",
    "isnt",
    "wont",
    "cant",
    "every",
    "always",
    "never",
    "just",
    "very",
    "really",
    "screen",
    "shows",
    "showing",
    "happens",
    "happening",
    "thing",
];

/// Distinctive terms from a symptom: quoted strings, identifiers, long words.
pub(super) fn symptom_terms(symptom: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    let push = |t: String, terms: &mut Vec<String>| {
        let t = t.trim().to_string();
        if t.len() >= 3 && !terms.iter().any(|x| x.eq_ignore_ascii_case(&t)) {
            terms.push(t);
        }
    };
    // Quoted strings are likely exact error text.
    let mut rest = symptom;
    while let Some(start) = rest.find(['"', '\'', '`']) {
        let quote = rest[start..].chars().next().unwrap();
        let after = &rest[start + quote.len_utf8()..];
        match after.find(quote) {
            Some(end) => {
                push(after[..end].to_string(), &mut terms);
                rest = &after[end + quote.len_utf8()..];
            }
            None => break,
        }
    }
    for word in symptom.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == ':')) {
        let w = word.trim_matches(':');
        if w.is_empty() {
            continue;
        }
        let is_ident = w.contains('_')
            || w.contains("::")
            || (w.chars().any(|c| c.is_ascii_uppercase())
                && w.chars().any(|c| c.is_ascii_lowercase())
                && w.len() >= 4)
            || w.chars().all(|c| c.is_ascii_digit()) && w.len() >= 3;
        if is_ident {
            push(w.to_string(), &mut terms);
        } else if w.len() >= 5 && !STOPWORDS.contains(&w.to_lowercase().as_str()) {
            push(w.to_lowercase(), &mut terms);
        }
        if terms.len() >= 24 {
            break;
        }
    }
    terms
}

#[derive(Default)]
pub(super) struct SearchHits {
    pub(super) per_file: BTreeMap<String, (usize, Vec<String>)>, // file -> (hits, sample evidence)
    pub(super) per_term: BTreeMap<String, usize>,
}

pub(super) fn search_workspace(root: &Path, terms: &[String]) -> SearchHits {
    let mut hits = SearchHits::default();
    if terms.is_empty() {
        return hits;
    }
    let lowered: Vec<(String, String)> = terms
        .iter()
        .map(|t| (t.clone(), t.to_lowercase()))
        .collect();
    for path in walk_sources(root, None) {
        let Some(text) = read_bounded(&path) else {
            continue;
        };
        let file = rel(root, &path);
        for (lineno, line) in text.lines().enumerate() {
            let ll = line.to_lowercase();
            for (term, lt) in &lowered {
                if ll.contains(lt.as_str()) {
                    *hits.per_term.entry(term.clone()).or_default() += 1;
                    let entry = hits.per_file.entry(file.clone()).or_default();
                    entry.0 += 1;
                    if entry.1.len() < 3 {
                        entry.1.push(format!(
                            "{}:{} `{}`",
                            file,
                            lineno + 1,
                            trunc(line.trim(), 90)
                        ));
                    }
                }
            }
        }
    }
    hits
}

pub(super) fn git_recent(root: &Path, suspect_files: &[String]) -> Vec<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(root)
        .args(["log", "--oneline", "-n", "15"]);
    if !suspect_files.is_empty() {
        cmd.arg("--");
        for f in suspect_files.iter().take(5) {
            cmd.arg(f);
        }
    }
    match cmd.output() {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

pub(super) fn probe_line(file: &str, line: usize, symptom: &str) -> String {
    let tag = format!(
        "[probe] {}:{} {}",
        file,
        line,
        trunc(&one_line(symptom), 60)
    );
    if file.ends_with(".py") {
        format!("print({tag:?}, flush=True)  # TODO probe: add state vars")
    } else if file.ends_with(".ts")
        || file.ends_with(".js")
        || file.ends_with(".tsx")
        || file.ends_with(".jsx")
    {
        format!("console.log({tag:?});  // TODO probe: add state vars")
    } else {
        format!("eprintln!({tag:?});  // TODO probe: add state vars with {{:?}}")
    }
}

/// 15 · Symptom → ranked hypotheses with code-search evidence, a git bisect
/// plan over recent commits touching suspect files, and probe lines to add
/// (preview only — nothing is edited).
pub fn natural_language_debugger(
    root: &Path,
    input: &str,
    active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let symptom = if !input.trim().is_empty() {
        input.trim().to_string()
    } else if let Some((_, text)) = active {
        // Fallback: first non-empty lines of the active buffer as the symptom.
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .take(3)
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        String::new()
    };
    if symptom.trim().is_empty() {
        row(
            &mut rows,
            "15 · NL debugger — describe the symptom",
            "input = what happens vs what you expected (exact error text helps); or open a file with the error",
        );
        return rows;
    }
    let symptom_l = symptom.to_lowercase();
    let terms = symptom_terms(&symptom);
    // Search for symptom terms plus the matched templates' code terms.
    let matched: Vec<&HypTemplate> = HYPOTHESES
        .iter()
        .filter(|h| h.keywords.iter().any(|k| symptom_l.contains(k)))
        .collect();
    let mut search_terms = terms.clone();
    for h in &matched {
        for t in h.search_terms {
            if !search_terms.iter().any(|x| x == t) {
                search_terms.push(t.to_string());
            }
        }
    }
    let hits = search_workspace(root, &search_terms);
    let mut suspects: Vec<(String, usize, Vec<String>)> = hits
        .per_file
        .iter()
        .map(|(f, (n, ev))| (f.clone(), *n, ev.clone()))
        .collect();
    suspects.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    row(
        &mut rows,
        format!("15 · NL debugger — {}", trunc(&one_line(&symptom), 110)),
        format!(
            "terms searched: {}; {} file(s) with hits. Hypotheses ranked by keyword match + code evidence",
            if terms.is_empty() {
                "(none distinctive)".into()
            } else {
                terms.join(", ")
            },
            suspects.len()
        ),
    );

    // Ranked hypotheses.
    let mut ranked: Vec<(u32, String, String)> = Vec::new();
    for h in &matched {
        let kw_hits = h
            .keywords
            .iter()
            .filter(|k| symptom_l.contains(**k))
            .count() as u32;
        let evidence: usize = h
            .search_terms
            .iter()
            .map(|t| hits.per_term.get(*t).copied().unwrap_or(0))
            .sum();
        let score = 50 + kw_hits * 10 + (evidence.min(30) as u32);
        let ev_text = if evidence > 0 {
            format!("{evidence} code hit(s) for {}", h.search_terms.join("/"))
        } else {
            format!("no code hits for {} — weaker", h.search_terms.join("/"))
        };
        ranked.push((
            score,
            h.title.to_string(),
            format!("evidence: {ev_text} · confirm/falsify: {}", h.test),
        ));
    }
    if ranked.is_empty() {
        for (title, test) in [
            (
                "Recent-change regression (no keyword signature matched)",
                "bisect recent commits (plan below); check what changed in suspect files",
            ),
            (
                "Input/state-dependent path not exercised by the happy path",
                "minimize the failing input; compare against a working input byte by byte",
            ),
            (
                "Environment/config difference (paths, env vars, versions)",
                "dump effective config at startup and diff against a working setup",
            ),
            (
                "Error is swallowed somewhere and surfaces as wrong behavior",
                "search for ignored Results/empty catches on the path and log them",
            ),
        ] {
            ranked.push((40, title.to_string(), format!("confirm/falsify: {test}")));
        }
    }
    ranked.sort_by_key(|b| std::cmp::Reverse(b.0));
    for (i, (score, title, hint)) in ranked.iter().enumerate() {
        row(
            &mut rows,
            format!("H{} · {} (score {})", i + 1, title, score),
            hint.clone(),
        );
    }

    // Suspect files with evidence.
    for (file, n, evidence) in suspects.iter().take(5) {
        row(
            &mut rows,
            format!("Suspect: {file} ({n} hits)"),
            evidence.join(" · "),
        );
    }

    // Bisect plan from git history.
    let suspect_names: Vec<String> = suspects.iter().take(5).map(|(f, _, _)| f.clone()).collect();
    let commits = git_recent(root, &suspect_names);
    if commits.is_empty() {
        row(
            &mut rows,
            "Bisect plan — no git history available",
            "not a git repo (or no commits touching suspects); initialize/track history to enable bisect",
        );
    } else {
        let test_cmd = if root.join("Cargo.toml").exists() {
            "cargo test"
        } else if root.join("package.json").exists() {
            "npm test"
        } else if root.join("requirements.txt").exists() || root.join("pyproject.toml").exists() {
            "pytest"
        } else {
            "<your repro command>"
        };
        let oldest = commits
            .last()
            .and_then(|c| c.split_whitespace().next())
            .unwrap_or("HEAD~10");
        row(
            &mut rows,
            format!(
                "Bisect plan — {} recent commit(s){}",
                commits.len(),
                if suspect_names.is_empty() {
                    ""
                } else {
                    " touching suspects"
                }
            ),
            format!(
                "preview only: git bisect start; git bisect bad HEAD; git bisect good {oldest}; then run `{test_cmd}` (or your repro) and mark good/bad each step; git bisect reset when done"
            ),
        );
        for c in commits.iter().take(8) {
            row(
                &mut rows,
                format!("  commit {c}"),
                "candidate regression point — check its diff against the symptom first",
            );
        }
    }

    // Probe insertion suggestions (preview only).
    let probe_targets: Vec<(String, usize)> = if !suspects.is_empty() {
        suspects
            .iter()
            .take(3)
            .map(|(f, _, ev)| {
                let line = ev
                    .first()
                    .and_then(|e| e.split(':').nth(1))
                    .and_then(|n| n.split_whitespace().next())
                    .and_then(|n| n.parse::<usize>().ok())
                    .unwrap_or(1);
                (f.clone(), line)
            })
            .collect()
    } else if let Some((path, _)) = active {
        vec![(rel(root, path), 1)]
    } else {
        Vec::new()
    };
    for (file, line) in probe_targets {
        row(
            &mut rows,
            format!("Probe (preview only) — insert near {file}:{line}"),
            probe_line(&file, line, &symptom),
        );
    }
    rows
}


#[cfg(test)]
mod tests {
    use super::super::*;

    // ---- 15 NL debugger ----

    #[test]
    fn symptom_terms_extract_quoted_and_idents() {
        let terms = symptom_terms(
            "app crashes with \"index out of bounds\" in render_frame when scrolling",
        );
        assert!(
            terms.iter().any(|t| t == "index out of bounds"),
            "{terms:?}"
        );
        assert!(terms.iter().any(|t| t == "render_frame"), "{terms:?}");
    }

    #[test]
    fn debugger_ranks_hypotheses_with_evidence_and_probes() {
        let root = temp_root("debug");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/ui.rs"),
            "fn render_frame() { let x = value.unwrap(); draw(x); }\n",
        )
        .unwrap();
        let rows = natural_language_debugger(
            &root,
            "the app crashes and panics when I open the editor",
            None,
        );
        assert!(rows.iter().any(|(t, _)| t.starts_with("H1")), "{rows:?}");
        assert!(
            rows.iter().any(|(t, _)| t.contains("Suspect: src/ui.rs")),
            "{rows:?}"
        );
        assert!(
            rows.iter()
                .any(|(t, h)| t.contains("Probe (preview only)") && h.contains("eprintln!")),
            "{rows:?}"
        );
        assert!(
            rows.iter().any(|(t, _)| t.contains("Bisect plan")),
            "{rows:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn debugger_without_symptom_asks() {
        let root = temp_root("debug-none");
        let rows = natural_language_debugger(&root, "", None);
        assert_eq!(rows.len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

}
