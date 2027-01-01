//! Deterministic parsers for the AI methods: stack frames, conflicts, location ranking.
#[allow(unused_imports)]
use super::*;

// ---------- Deterministic parsers for the AI methods ----------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackFrame {
    pub path: String,
    pub line: usize,
    pub function: String,
}

/// Parse stack frames from Rust panics/backtraces, Python tracebacks,
/// JS/TS stacks, and generic `path:line` mentions. Frames keep source
/// order (innermost first as printed); duplicates collapse.
pub fn parse_stack_frames(text: &str) -> Vec<StackFrame> {
    let mut frames: Vec<StackFrame> = Vec::new();
    let mut push = |path: &str, line: usize, function: &str, frames: &mut Vec<StackFrame>| {
        let path = path
            .trim()
            .trim_matches(['"', '\'', '(', ')'])
            .replace('\\', "/");
        if path.is_empty() || line == 0 || !path.contains('.') {
            return;
        }
        let frame = StackFrame {
            path,
            line,
            function: function.trim().chars().take(120).collect(),
        };
        if !frames.contains(&frame) {
            frames.push(frame);
        }
    };
    for raw in text.lines() {
        let line = raw.trim();
        // Python: File "x.py", line 42, in func
        if let Some(rest) = line.strip_prefix("File \"")
            && let Some((path, tail)) = rest.split_once('"')
            && let Some(num) = tail
                .split("line ")
                .nth(1)
                .and_then(|t| t.split(|c: char| !c.is_ascii_digit()).next())
                .and_then(|n| n.parse::<usize>().ok())
        {
            let func = tail.split(", in ").nth(1).unwrap_or("");
            push(path, num, func, &mut frames);
            continue;
        }
        // Generic path:line[:col] — also covers Rust `at src/x.rs:42:9`
        // and JS `at func (src/x.ts:42:9)`.
        for token in line.split_whitespace() {
            let token = token.trim_matches(['(', ')', ',', '"', '\'']);
            let parts: Vec<&str> = token.rsplitn(3, ':').collect();
            // parts: [col?, line, path...] reversed
            let (path, line_no) = if parts.len() == 3
                && parts[0].chars().all(|c| c.is_ascii_digit())
                && parts[1].chars().all(|c| c.is_ascii_digit())
            {
                (parts[2], parts[1].parse::<usize>().unwrap_or(0))
            } else if parts.len() >= 2 && parts[0].chars().all(|c| c.is_ascii_digit()) {
                (
                    token.rsplit_once(':').map(|(p, _)| p).unwrap_or(token),
                    parts[0].parse::<usize>().unwrap_or(0),
                )
            } else {
                continue;
            };
            // Windows drive letters and URLs are not frames.
            if path.len() <= 2 || path.contains("://") {
                continue;
            }
            let func = if line.starts_with("at ") {
                line[3..].split(['(', ' ']).next().unwrap_or("")
            } else {
                ""
            };
            push(path, line_no, func, &mut frames);
        }
    }
    frames.truncate(64);
    frames
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictHunk {
    pub ours_label: String,
    pub theirs_label: String,
    pub ours: String,
    pub base: Option<String>,
    pub theirs: String,
}

/// Parse git conflict markers (including diff3 base sections).
pub fn parse_conflicts(text: &str) -> Vec<ConflictHunk> {
    #[derive(PartialEq)]
    enum Side {
        None,
        Ours,
        Base,
        Theirs,
    }
    let mut hunks = Vec::new();
    let mut side = Side::None;
    let (mut ours, mut base, mut theirs) = (String::new(), String::new(), String::new());
    let (mut ours_label, mut theirs_label) = (String::new(), String::new());
    let mut has_base = false;
    for line in text.lines() {
        if let Some(label) = line.strip_prefix("<<<<<<<") {
            side = Side::Ours;
            ours_label = label.trim().to_string();
            ours.clear();
            base.clear();
            theirs.clear();
            has_base = false;
        } else if line.starts_with("|||||||") && side == Side::Ours {
            side = Side::Base;
            has_base = true;
        } else if line.starts_with("=======") && matches!(side, Side::Ours | Side::Base) {
            side = Side::Theirs;
        } else if let Some(label) = line.strip_prefix(">>>>>>>") {
            if side == Side::Theirs {
                theirs_label = label.trim().to_string();
                hunks.push(ConflictHunk {
                    ours_label: std::mem::take(&mut ours_label),
                    theirs_label: std::mem::take(&mut theirs_label),
                    ours: std::mem::take(&mut ours),
                    base: has_base.then(|| std::mem::take(&mut base)),
                    theirs: std::mem::take(&mut theirs),
                });
            }
            side = Side::None;
        } else {
            let buf = match side {
                Side::Ours => &mut ours,
                Side::Base => &mut base,
                Side::Theirs => &mut theirs,
                Side::None => continue,
            };
            buf.push_str(line);
            buf.push('\n');
        }
    }
    hunks
}

/// Deterministic conflict resolution when it is provably safe:
/// identical sides, one side empty, one side equal to base (the other
/// side is the only change), or one side a superset line-prefix of the
/// other. Returns the resolved text; `None` means a model/human must
/// decide — never guess-merge semantics.
pub fn resolve_conflict_deterministic(hunk: &ConflictHunk) -> Option<String> {
    if hunk.ours == hunk.theirs {
        return Some(hunk.ours.clone());
    }
    if hunk.ours.trim().is_empty() {
        return Some(hunk.theirs.clone());
    }
    if hunk.theirs.trim().is_empty() {
        return Some(hunk.ours.clone());
    }
    if let Some(base) = &hunk.base {
        if &hunk.ours == base {
            return Some(hunk.theirs.clone());
        }
        if &hunk.theirs == base {
            return Some(hunk.ours.clone());
        }
    }
    if hunk.ours.starts_with(&hunk.theirs) || hunk.theirs.starts_with(&hunk.ours) {
        return Some(if hunk.ours.len() >= hunk.theirs.len() {
            hunk.ours.clone()
        } else {
            hunk.theirs.clone()
        });
    }
    None
}

/// Tokenize for lexical ranking: lowercase alphanumeric + underscore,
/// split camelCase and snake_case so "retryBackoff" matches "retry".
pub fn search_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut prev_lower = false;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            if ch.is_uppercase() && prev_lower && !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            prev_lower = ch.is_lowercase() || ch.is_ascii_digit();
            current.extend(ch.to_lowercase());
        } else {
            if current.len() >= 2 {
                tokens.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
            prev_lower = false;
        }
    }
    if current.len() >= 2 {
        tokens.push(current);
    }
    tokens
}

#[derive(Clone, Debug)]
pub struct RankedLocation {
    pub path: String,
    pub line: usize,
    pub text: String,
    pub score: f64,
    pub matched_terms: Vec<String>,
}

/// BM25-lite ranking of candidate lines against a natural-language
/// query. Deterministic fallback/complement to embedding retrieval:
/// rare query terms weigh more (idf over the candidate set), symbol
/// definitions and path matches get a boost, stopwords are dropped.
pub fn rank_locations(
    query: &str,
    candidates: &[(String, usize, String)],
    limit: usize,
) -> Vec<RankedLocation> {
    const STOP: &[&str] = &[
        "the", "a", "an", "where", "is", "are", "how", "does", "do", "what", "when", "which",
        "that", "this", "with", "for", "and", "code", "file", "function", "handled", "handling",
    ];
    let query_terms: Vec<String> = search_tokens(query)
        .into_iter()
        .filter(|t| !STOP.contains(&t.as_str()))
        .collect();
    if query_terms.is_empty() || candidates.is_empty() {
        return Vec::new();
    }
    let n = candidates.len() as f64;
    let mut df: HashMap<&str, usize> = HashMap::new();
    let candidate_tokens: Vec<Vec<String>> = candidates
        .iter()
        .map(|(path, _, text)| {
            let mut tokens = search_tokens(text);
            tokens.extend(search_tokens(path));
            tokens
        })
        .collect();
    for tokens in &candidate_tokens {
        for term in &query_terms {
            if tokens.iter().any(|t| t == term) {
                *df.entry(term.as_str()).or_insert(0) += 1;
            }
        }
    }
    let mut ranked: Vec<RankedLocation> = candidates
        .iter()
        .zip(&candidate_tokens)
        .filter_map(|((path, line, text), tokens)| {
            let mut score = 0.0f64;
            let mut matched = Vec::new();
            for term in &query_terms {
                let tf = tokens.iter().filter(|t| *t == term).count() as f64;
                if tf > 0.0 {
                    let idf = ((n + 1.0) / (*df.get(term.as_str()).unwrap_or(&1) as f64 + 0.5))
                        .ln()
                        + 1.0;
                    score += idf * (tf / (tf + 1.2));
                    matched.push(term.clone());
                }
            }
            if matched.is_empty() {
                return None;
            }
            // Coverage: matching more distinct query terms beats
            // repeating one term.
            score *= 0.5 + matched.len() as f64 / query_terms.len() as f64;
            let trimmed = text.trim_start();
            if [
                "fn ",
                "pub fn",
                "def ",
                "class ",
                "function ",
                "struct ",
                "impl ",
                "func ",
            ]
            .iter()
            .any(|kw| trimmed.starts_with(kw))
            {
                score *= 1.6;
            }
            if search_tokens(path).iter().any(|t| query_terms.contains(t)) {
                score *= 1.3;
            }
            Some(RankedLocation {
                path: path.clone(),
                line: *line,
                text: text.trim().chars().take(200).collect(),
                score,
                matched_terms: matched,
            })
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.line.cmp(&b.line))
    });
    ranked.truncate(limit.max(1));
    ranked
}

/// Mutation/property check plan for generated tests, by language:
/// the operators a mutation run should apply and the property shapes
/// worth asserting. Deterministic plan; execution is the caller's.
pub fn test_strengthening_plan(language: &str) -> (Vec<&'static str>, Vec<&'static str>) {
    let mutations = vec![
        "negate conditionals (== <-> !=, < <-> >=)",
        "off-by-one on bounds and lengths",
        "replace arithmetic (+ <-> -, * -> /)",
        "return default/empty instead of computed value",
        "drop a side effect / early-return",
        "swap argument order at call sites",
    ];
    let properties = match language.to_ascii_lowercase().as_str() {
        "rust" => vec![
            "round-trip: parse(serialize(x)) == x for generated x",
            "idempotence where the API claims it",
            "no panic on arbitrary byte/UTF-8 input (fuzz-shaped)",
            "ordering invariants hold after every operation",
        ],
        "python" => vec![
            "round-trip: loads(dumps(x)) == x (hypothesis strategies)",
            "invariant preserved across random operation sequences",
            "no exception type outside the documented set",
        ],
        _ => vec![
            "round-trip encode/decode identity",
            "idempotence and monotonicity where claimed",
            "boundary inputs: empty, single, maximal",
        ],
    };
    (mutations, properties)
}


#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn stack_frames_parse_rust_python_js() {
        let frames = parse_stack_frames(
            "thread panicked at src/parse.rs:42:9:\n  File \"app/main.py\", line 7, in run\n    at retryBackoff (src/net.ts:10:3)",
        );
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0].path, "src/parse.rs");
        assert_eq!(frames[0].line, 42);
        assert_eq!(frames[1].function, "run");
        assert_eq!(frames[2].function, "retryBackoff");
    }

    #[test]
    fn conflicts_parse_and_resolve_deterministically() {
        let text = "a\n<<<<<<< HEAD\nx\n||||||| base\ny\n=======\ny\n>>>>>>> branch\nb\n";
        let hunks = parse_conflicts(text);
        assert_eq!(hunks.len(), 1);
        // Theirs == base, so ours is the only change.
        assert_eq!(
            resolve_conflict_deterministic(&hunks[0]).as_deref(),
            Some("x\n")
        );
        let hard = ConflictHunk {
            ours_label: "HEAD".into(),
            theirs_label: "b".into(),
            ours: "x\n".into(),
            base: None,
            theirs: "z\n".into(),
        };
        assert_eq!(resolve_conflict_deterministic(&hard), None);
    }

    #[test]
    fn rank_locations_prefers_definitions_and_coverage() {
        let candidates = vec![
            (
                "src/net.rs".into(),
                10,
                "fn retry_backoff(attempt: u32) -> u64 {".into(),
            ),
            ("src/log.rs".into(), 3, "// retry retry retry".into()),
            ("src/ui.rs".into(), 1, "fn render() {}".into()),
        ];
        let ranked = rank_locations("where is retry backoff handled", &candidates, 5);
        assert_eq!(ranked[0].path, "src/net.rs");
        assert!(ranked.iter().all(|r| r.path != "src/ui.rs"));
    }
}
