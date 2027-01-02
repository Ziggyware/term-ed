//! Advanced multi-line ghost completions — shared core for TUI and
//! desktop. Viability doctrine (Michael, 2027-01-01): a wrong
//! multi-line block is worse than none, so this engine is built
//! around suppression and grounding, not raw generation:
//!
//! * Context is packed by information value (enclosing signature,
//!   imports, in-scope identifiers, recent-edit hunks, retrieved
//!   similar code, diagnostics) into a proper Qwen2.5-Coder FIM
//!   (fill-in-the-middle) prompt, token-budgeted by latency tier.
//! * Candidates from every source (local model, AI provider, LSP
//!   snippet expansion, deterministic structure prediction, repeated
//!   pattern continuation, next-edit prediction) are ranked by
//!   parse/balance validity, identifier grounding (suggested names
//!   must exist in scope/index), style match and historical
//!   acceptance; below the confidence floor nothing is shown.
//! * Per-language stop rules end generation at block boundaries.
//! * Telemetry is real counted state: shown/accepted per source,
//!   latency samples, grounding rate — displayed, never estimated.
//!
//! The offline viability eval (`tools/completion-eval.py` plus the
//! scoring functions here) replays held-out lines from this repo and
//! measures exact/near match, grounding and latency per preset so
//! defaults are chosen by evidence.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::config::MultilineCompletionConfig;

/// Where a candidate came from. Ranking weights and historical
/// acceptance are tracked per source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    LocalModel,
    AiProvider,
    LspSnippet,
    Structure,
    Pattern,
    NextEdit,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::LocalModel => "local model",
            Source::AiProvider => "AI provider",
            Source::LspSnippet => "LSP snippet",
            Source::Structure => "structure",
            Source::Pattern => "pattern",
            Source::NextEdit => "next-edit",
        }
    }
    pub fn weight(self, cfg: &MultilineCompletionConfig) -> u32 {
        match self {
            Source::LocalModel => cfg.weight_local_model,
            Source::AiProvider => cfg.weight_ai_provider,
            // Next-edit rides the pattern weight: it is deterministic
            // trajectory inference, not a model guess.
            Source::Pattern | Source::NextEdit => cfg.weight_pattern,
            Source::LspSnippet => cfg.weight_lsp_snippets,
            Source::Structure => cfg.weight_structure,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub text: String,
    pub source: Source,
    /// 0-100 after ranking gates.
    pub confidence: u32,
    /// Fraction of suggested identifiers grounded in scope/index.
    pub grounding: f32,
    pub label: String,
}

/// Deterministic context spine gathered at the caret.
#[derive(Clone, Debug, Default)]
pub struct Context {
    pub language: String,
    pub path: String,
    /// Text before the caret (bounded by config prefix_lines).
    pub prefix: String,
    /// Text after the caret (bounded by suffix_lines).
    pub suffix: String,
    /// Current line up to the caret, and its indentation.
    pub line_prefix: String,
    pub indent: String,
    /// Enclosing signature/scope lines, outermost first.
    pub scope: Vec<String>,
    pub imports: Vec<String>,
    /// Identifiers known in scope / workspace index.
    pub identifiers: HashSet<String>,
    /// Recently edited hunks (old -> new), newest first.
    pub recent_edits: Vec<(String, String)>,
    /// Retrieved similar code snippets (workspace index/embeddings).
    pub retrieved: Vec<String>,
    pub diagnostics: Vec<String>,
    /// Buffer revision + caret, for stale-result discard.
    pub revision: u64,
    pub line: usize,
    pub col: usize,
}

impl Context {
    /// Stable cache key: language + tail of prefix + head of suffix.
    pub fn cache_key(&self) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        let mut mix = |bytes: &[u8]| {
            for b in bytes {
                h ^= *b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
        };
        mix(self.language.as_bytes());
        let tail: String = self
            .prefix
            .chars()
            .rev()
            .take(1200)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        mix(tail.as_bytes());
        mix(self.suffix.chars().take(400).collect::<String>().as_bytes());
        h
    }
}

/// Per-language-family generation rules: stop sequences and what a
/// block boundary looks like. Michael's stack first: Rust, C#,
/// TypeScript/JavaScript, Python; generic fallback for the rest.
pub struct LangRules {
    pub family: &'static str,
    pub stops: &'static [&'static str],
    pub line_comment: &'static str,
    pub brace_blocks: bool,
}

pub fn lang_rules(language: &str) -> LangRules {
    match language {
        "rust" => LangRules {
            family: "rust",
            stops: &["\nfn ", "\nimpl ", "\nstruct ", "\nenum ", "\n#["],
            line_comment: "//",
            brace_blocks: true,
        },
        "csharp" | "c#" => LangRules {
            family: "csharp",
            stops: &[
                "\nclass ",
                "\nnamespace ",
                "\npublic ",
                "\nprivate ",
                "\nprotected ",
            ],
            line_comment: "//",
            brace_blocks: true,
        },
        "typescript" | "javascript" | "tsx" | "jsx" => LangRules {
            family: "ts-js",
            stops: &[
                "\nfunction ",
                "\nclass ",
                "\nexport ",
                "\nconst ",
                "\ninterface ",
            ],
            line_comment: "//",
            brace_blocks: true,
        },
        "python" => LangRules {
            family: "python",
            stops: &["\ndef ", "\nclass ", "\nasync def "],
            line_comment: "#",
            brace_blocks: false,
        },
        "go" => LangRules {
            family: "go",
            stops: &["\nfunc ", "\ntype "],
            line_comment: "//",
            brace_blocks: true,
        },
        _ => LangRules {
            family: "generic",
            stops: &[],
            line_comment: "//",
            brace_blocks: true,
        },
    }
}

/// Language id from a path extension (completion-local; the LSP layer
/// has its own richer mapping).
pub fn language_of(path: &str) -> String {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "rs" => "rust",
        "cs" => "csharp",
        "ts" => "typescript",
        "tsx" => "tsx",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "jsx",
        "py" => "python",
        "go" => "go",
        "toml" => "toml",
        "json" => "json",
        "md" => "markdown",
        "sh" | "bash" => "shell",
        "c" | "h" => "c",
        "cpp" | "cc" | "hpp" => "cpp",
        "java" => "java",
        "rb" => "ruby",
        "php" => "php",
        _ => "text",
    }
    .to_string()
}

/// Model tier: viability scales with hardware. Detected from the
/// configured model id; settings UI recommends the next tier up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelTier {
    /// ~0.5B local ONNX (shipped default). Needs tight context.
    Tiny,
    /// 1.5-3B local. Noticeably better blocks.
    Small,
    /// 7B+ local or custom endpoint.
    Large,
    /// Remote AI provider.
    Provider,
    Unknown,
}

pub fn model_tier(model_id: &str, provider: bool) -> ModelTier {
    if provider {
        return ModelTier::Provider;
    }
    let m = model_id.to_ascii_lowercase();
    if m.contains("0.5b") || m.contains("0.6b") || m.contains("1b") && !m.contains("1.5b") {
        ModelTier::Tiny
    } else if m.contains("1.5b") || m.contains("3b") || m.contains("4b") {
        ModelTier::Small
    } else if m.contains("7b")
        || m.contains("8b")
        || m.contains("14b")
        || m.contains("32b")
        || m.contains("70b")
    {
        ModelTier::Large
    } else {
        ModelTier::Unknown
    }
}

impl ModelTier {
    pub fn label(self) -> &'static str {
        match self {
            ModelTier::Tiny => "tiny (~0.5B local)",
            ModelTier::Small => "small (1.5-3B local)",
            ModelTier::Large => "large (7B+ local/custom)",
            ModelTier::Provider => "AI provider",
            ModelTier::Unknown => "unknown model",
        }
    }
    /// Context token budget this tier can use without latency death.
    pub fn context_tokens(self) -> usize {
        match self {
            ModelTier::Tiny => 1024,
            ModelTier::Small => 2048,
            ModelTier::Large => 4096,
            ModelTier::Provider => 8192,
            ModelTier::Unknown => 1536,
        }
    }
    pub fn upgrade_hint(self) -> Option<&'static str> {
        match self {
            ModelTier::Tiny => Some(
                "0.5B is the viability floor: set intellisense.multiline.model to a 1.5B-3B coder model (e.g. Qwen2.5-Coder-1.5B/3B ONNX, ~1-2 GB) or enable the AI provider source for materially better blocks",
            ),
            ModelTier::Small => Some(
                "a 7B+ coder model via custom endpoint, or the AI provider source, raises block quality further",
            ),
            ModelTier::Unknown => Some(
                "model size not recognised; a Qwen2.5-Coder 1.5B+ (or provider) is the recommended tier",
            ),
            _ => None,
        }
    }
}

/// Pack context by information value into a FIM prompt. Qwen2.5-Coder
/// FIM format: <|fim_prefix|> ... <|fim_suffix|> ... <|fim_middle|>.
/// Retrieved/recent-edit/import context rides in a comment header
/// inside the prefix so the model sees it without breaking FIM.
pub fn fim_prompt(ctx: &Context, cfg: &MultilineCompletionConfig, tier: ModelTier) -> String {
    let rules = lang_rules(&ctx.language);
    let budget_chars = tier.context_tokens() * 4;
    let mut header = String::new();
    let mut push_section = |title: &str, lines: &[String], cap: usize| {
        if lines.is_empty() {
            return;
        }
        header.push_str(&format!("{} {title}\n", rules.line_comment));
        for line in lines.iter().take(cap) {
            header.push_str(&format!("{} {}\n", rules.line_comment, line.trim_end()));
        }
    };
    if cfg.use_workspace_index {
        push_section("similar code in workspace:", &ctx.retrieved, 24);
    }
    if cfg.use_recent_edits && !ctx.recent_edits.is_empty() {
        let edits: Vec<String> = ctx
            .recent_edits
            .iter()
            .take(4)
            .map(|(old, new)| format!("recent edit: {old:?} -> {new:?}"))
            .collect();
        push_section("edit trajectory:", &edits, 4);
    }
    if cfg.use_diagnostics {
        push_section("diagnostics to avoid reintroducing:", &ctx.diagnostics, 6);
    }
    // Prefix tail gets the largest share; suffix enough to close the
    // block correctly; header is capped so it never starves the code.
    let header_cap = budget_chars / 4;
    if header.len() > header_cap {
        header.truncate(header_cap);
    }
    let rest = budget_chars.saturating_sub(header.len());
    let prefix_cap = rest * 3 / 4;
    let suffix_cap = rest - prefix_cap;
    let prefix_tail: String = ctx
        .prefix
        .chars()
        .rev()
        .take(prefix_cap)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let suffix_head: String = ctx.suffix.chars().take(suffix_cap).collect();
    format!("<|fim_prefix|>{header}{prefix_tail}<|fim_suffix|>{suffix_head}<|fim_middle|>")
}

/// Clean a raw model completion: strip fences/FIM tokens, cut at the
/// first per-language stop, remove overlap with the suffix (the model
/// often regenerates the closing lines), cap lines/chars.
pub fn clean_model_output(
    raw: &str,
    ctx: &Context,
    cfg: &MultilineCompletionConfig,
) -> Option<String> {
    let mut text = raw
        .replace("<|fim_prefix|>", "")
        .replace("<|fim_suffix|>", "")
        .replace("<|fim_middle|>", "")
        .replace("<|endoftext|>", "")
        .replace("<|file_sep|>", "");
    if let Some(start) = text.find("```") {
        let after = &text[start + 3..];
        let after = after.splitn(2, '\n').nth(1).unwrap_or("");
        text = after.split("```").next().unwrap_or("").to_string();
    }
    // The model sometimes echoes the current line prefix; drop it.
    if !ctx.line_prefix.trim().is_empty()
        && let Some(stripped) = text.strip_prefix(ctx.line_prefix.trim_start())
    {
        text = stripped.to_string();
    }
    let rules = lang_rules(&ctx.language);
    for stop in rules.stops {
        if let Some(at) = text.find(stop) {
            text.truncate(at);
        }
    }
    // Suffix overlap: longest suffix-head prefix that ends the text.
    let suffix_head: String = ctx.suffix.chars().take(200).collect();
    for n in (8..=suffix_head.len().min(text.len())).rev() {
        if suffix_head.is_char_boundary(n) && text.ends_with(&suffix_head[..n]) {
            text.truncate(text.len() - n);
            break;
        }
    }
    let text = cap_text(text.trim_end_matches(['\n', ' ']).to_string(), cfg);
    (!text.trim().is_empty()).then_some(text)
}

pub fn cap_text(text: String, cfg: &MultilineCompletionConfig) -> String {
    let mut lines: Vec<&str> = text.lines().take(cfg.max_lines).collect();
    let mut out = lines.join("\n");
    if out.chars().count() > cfg.max_chars {
        out = out.chars().take(cfg.max_chars).collect();
        if let Some(at) = out.rfind('\n') {
            out.truncate(at);
        }
    }
    lines.clear();
    out
}

/// Identifiers in a code fragment (rough lexical scan; strings and
/// comments still contribute, which only loosens grounding slightly).
pub fn identifiers_in(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() || c == '_' {
            cur.push(c);
        } else {
            if cur.len() > 1 && !cur.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                out.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
    if cur.len() > 1 {
        out.push(cur);
    }
    out
}

const KEYWORDS: &[&str] = &[
    "fn",
    "let",
    "mut",
    "if",
    "else",
    "match",
    "for",
    "while",
    "loop",
    "return",
    "struct",
    "enum",
    "impl",
    "trait",
    "pub",
    "use",
    "mod",
    "const",
    "static",
    "self",
    "Self",
    "true",
    "false",
    "None",
    "Some",
    "Ok",
    "Err",
    "class",
    "public",
    "private",
    "protected",
    "void",
    "int",
    "string",
    "bool",
    "var",
    "new",
    "async",
    "await",
    "function",
    "return",
    "export",
    "import",
    "from",
    "def",
    "None",
    "True",
    "False",
    "in",
    "is",
    "not",
    "and",
    "or",
    "with",
    "as",
    "pass",
    "raise",
    "try",
    "except",
    "finally",
    "this",
    "base",
    "namespace",
    "using",
    "get",
    "set",
    "where",
    "when",
    "switch",
    "case",
    "break",
    "continue",
    "typeof",
    "sizeof",
];

/// Fraction of non-keyword identifiers in `text` that exist in the
/// known set. Hallucinated names are the top trust-killer; this is
/// the gate that keeps them off screen.
pub fn grounding(text: &str, known: &HashSet<String>) -> f32 {
    let ids: Vec<String> = identifiers_in(text)
        .into_iter()
        .filter(|i| !KEYWORDS.contains(&i.as_str()))
        .collect();
    if ids.is_empty() {
        return 1.0;
    }
    let grounded = ids.iter().filter(|i| known.contains(*i)).count();
    grounded as f32 / ids.len() as f32
}

/// Delimiter balance of candidate + surrounding context: the
/// candidate must not leave the block more unbalanced than it found
/// it (closing an open block is good; opening unclosed is bad).
pub fn balance_score(text: &str, ctx: &Context) -> f32 {
    let count = |s: &str, open: char, close: char| -> i64 {
        s.chars().filter(|c| *c == open).count() as i64
            - s.chars().filter(|c| *c == close).count() as i64
    };
    let mut score = 1.0f32;
    for (open, close) in [('{', '}'), ('(', ')'), ('[', ']')] {
        let before = count(&ctx.prefix, open, close);
        let delta = count(text, open, close);
        let after = before + delta;
        if after < 0 {
            score -= 0.5; // closes more than was open: broken
        } else if delta > 0 && after > before.max(0) {
            // Opens new unclosed delimiters: only acceptable if the
            // suffix closes them.
            let suffix_close = count(&ctx.suffix, open, close);
            if after + suffix_close > 0 {
                score -= 0.25;
            }
        }
    }
    score.clamp(0.0, 1.0)
}

/// Style match: indentation unit and naming idiom vs the file.
pub fn style_score(text: &str, ctx: &Context) -> f32 {
    let mut score = 1.0f32;
    let unit = if ctx.prefix.contains("\n\t") {
        "\t"
    } else {
        "    "
    };
    for line in text.lines().skip(1) {
        if line.starts_with(' ') && unit == "\t" {
            score -= 0.1;
        }
        if line.starts_with('\t') && unit != "\t" {
            score -= 0.1;
        }
        if line.ends_with(' ') {
            score -= 0.05;
        }
    }
    score.clamp(0.0, 1.0)
}

/// Rank + suppress. Confidence = base(source, historical acceptance)
/// x grounding x balance x style x weight, gated by min_confidence.
/// Duplicate-of-existing and diagnostic-reintroducing candidates die.
pub fn rank(
    mut candidates: Vec<Candidate>,
    ctx: &Context,
    cfg: &MultilineCompletionConfig,
    history: &HashMap<Source, (u64, u64)>, // shown, accepted
) -> Vec<Candidate> {
    let existing: HashSet<String> = ctx
        .prefix
        .lines()
        .chain(ctx.suffix.lines())
        .map(|l| l.trim().to_string())
        .collect();
    candidates.retain(|c| {
        let trimmed = c.text.trim();
        if trimmed.is_empty() {
            return false;
        }
        // Whole candidate already present verbatim nearby: duplicate.
        if trimmed.lines().count() > 1
            && trimmed
                .lines()
                .all(|l| existing.contains(l.trim()) || l.trim().is_empty())
        {
            return false;
        }
        // Reintroduces a known diagnostic's offending text.
        if cfg.use_diagnostics
            && ctx
                .diagnostics
                .iter()
                .any(|d| d.len() > 12 && trimmed.contains(d.as_str()))
        {
            return false;
        }
        true
    });
    for c in &mut candidates {
        c.grounding = grounding(&c.text, &ctx.identifiers);
        let (shown, accepted) = history.get(&c.source).copied().unwrap_or((0, 0));
        // Laplace-smoothed historical acceptance; neutral 0.5 prior.
        let hist = (accepted as f32 + 2.0) / (shown as f32 + 4.0);
        let base = match c.source {
            Source::Structure => 0.85,
            Source::NextEdit => 0.8,
            Source::LspSnippet => 0.75,
            Source::Pattern => 0.65,
            Source::LocalModel => 0.7,
            Source::AiProvider => 0.8,
        };
        let conf = base
            * (0.35 + 0.65 * c.grounding)
            * balance_score(&c.text, ctx)
            * style_score(&c.text, ctx)
            * (0.6 + 0.8 * hist)
            * (c.source.weight(cfg) as f32 / 100.0);
        c.confidence = (conf * 100.0).round().clamp(0.0, 100.0) as u32;
    }
    candidates.retain(|c| c.confidence >= cfg.min_confidence);
    candidates.sort_by(|a, b| b.confidence.cmp(&a.confidence));
    candidates.dedup_by(|a, b| a.text.trim() == b.text.trim());
    candidates.truncate(6);
    candidates
}

/// Deterministic structure prediction: close the open block, scaffold
/// match/if/for bodies from the line above the caret. Instant, always
/// available, never hallucinates identifiers.
pub fn structure_candidates(ctx: &Context, cfg: &MultilineCompletionConfig) -> Vec<Candidate> {
    let mut out = Vec::new();
    let rules = lang_rules(&ctx.language);
    let prev = ctx
        .prefix
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_string();
    let ind = &ctx.indent;
    let mut push = |text: String, label: &str| {
        out.push(Candidate {
            text: cap_text(text, cfg),
            source: Source::Structure,
            confidence: 0,
            grounding: 1.0,
            label: label.to_string(),
        });
    };
    if rules.brace_blocks {
        let opens = ctx.prefix.matches('{').count() as i64 - ctx.prefix.matches('}').count() as i64;
        let suffix_closes =
            ctx.suffix.matches('}').count() as i64 - ctx.suffix.matches('{').count() as i64;
        if opens > suffix_closes && ctx.line_prefix.trim().is_empty() {
            let mut text = String::new();
            for depth in (0..(opens - suffix_closes).min(3)).rev() {
                if depth > 0 {
                    text.push('\n');
                }
                text.push_str(&"    ".repeat(depth as usize));
                text.push('}');
            }
            push(text, "close open block");
        }
        if prev.ends_with('{') && ctx.line_prefix.trim().is_empty() {
            if prev.contains("match ") {
                push(
                    format!("{ind}    _ => {{}}\n{ind}}}"),
                    "match wildcard arm + close",
                );
            } else if prev.starts_with("if ") || prev.contains(" if ") {
                push(format!("{ind}    \n{ind}}}"), "if body + close");
            } else if prev.contains("fn ") || prev.contains("=>") {
                push(format!("{ind}    \n{ind}}}"), "body + close");
            }
        }
        if (prev.ends_with("=> {") || prev.ends_with("=>")) && ctx.line_prefix.trim().is_empty() {
            push(format!("{ind}    \n{ind}}}"), "arm body + close");
        }
    } else {
        // Python-family: indent body after ':' header.
        if prev.ends_with(':') && ctx.line_prefix.trim().is_empty() {
            let body = if prev.starts_with("def ") || prev.starts_with("async def ") {
                format!("{ind}    pass")
            } else if prev.starts_with("class ") {
                format!("{ind}    pass")
            } else {
                format!("{ind}    ")
            };
            push(body, "indented body");
        }
    }
    out
}

/// Repeated-pattern continuation: if the lines above form a repeated
/// shape (table rows, match arms, config stanzas, test cases), emit
/// the next instance with incremented numbers / next identifier.
pub fn pattern_candidates(ctx: &Context, cfg: &MultilineCompletionConfig) -> Vec<Candidate> {
    let lines: Vec<&str> = ctx.prefix.lines().collect();
    if lines.len() < 3 || !ctx.line_prefix.trim().is_empty() {
        return Vec::new();
    }
    // Shape = line with digits/identifiers abstracted.
    let shape = |l: &str| -> String {
        let mut s = String::new();
        let mut in_id = false;
        for c in l.chars() {
            if c.is_alphanumeric() || c == '_' {
                if !in_id {
                    s.push('#');
                    in_id = true;
                }
            } else {
                in_id = false;
                s.push(c);
            }
        }
        s
    };
    let recent: Vec<&&str> = lines
        .iter()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .take(4)
        .collect();
    if recent.len() < 2 {
        return Vec::new();
    }
    let s0 = shape(recent[0]);
    if s0.trim_matches(['#', ' ', '\t']).is_empty() {
        return Vec::new();
    }
    let repeats = recent.iter().filter(|l| shape(l) == s0).count();
    if repeats < 2 {
        return Vec::new();
    }
    // Next instance: copy newest line, increment trailing numbers.
    let mut next = recent[0].to_string();
    let mut bumped = String::new();
    let mut num = String::new();
    for c in next.chars() {
        if c.is_ascii_digit() {
            num.push(c);
        } else {
            if !num.is_empty() {
                bumped.push_str(&(num.parse::<u64>().unwrap_or(0) + 1).to_string());
                num.clear();
            }
            bumped.push(c);
        }
    }
    if !num.is_empty() {
        bumped.push_str(&(num.parse::<u64>().unwrap_or(0) + 1).to_string());
    }
    next = bumped;
    vec![Candidate {
        text: cap_text(next.trim_start_matches(['\n']).to_string(), cfg),
        source: Source::Pattern,
        confidence: 0,
        grounding: 1.0,
        label: format!("continue repeated pattern ({repeats} above)"),
    }]
}

/// Next-edit prediction: if a recent edit renamed/replaced a token
/// and the old token still appears at/near the caret context, offer
/// the analogous replacement as a completion.
pub fn next_edit_candidates(ctx: &Context, cfg: &MultilineCompletionConfig) -> Vec<Candidate> {
    let mut out = Vec::new();
    for (old, new) in &ctx.recent_edits {
        let (old, new) = (old.trim(), new.trim());
        if old.len() < 3 || new.is_empty() || old == new || old.contains('\n') {
            continue;
        }
        // The caret line still contains the old token after the caret:
        // completing means applying the same replacement.
        let caret_line_suffix = ctx.suffix.lines().next().unwrap_or("");
        if caret_line_suffix.contains(old) {
            out.push(Candidate {
                text: cap_text(caret_line_suffix.replacen(old, new, 1), cfg),
                source: Source::NextEdit,
                confidence: 0,
                grounding: 1.0,
                label: format!("apply recent edit {old:?} -> {new:?} here"),
            });
        }
    }
    out
}

/// Expand an LSP snippet/completion insert text to a multi-line
/// candidate (tabstops become their defaults; $0 removed).
pub fn snippet_candidate(
    label: &str,
    insert_text: &str,
    cfg: &MultilineCompletionConfig,
) -> Option<Candidate> {
    let (expanded, _stops) = crate::lsp::expand_snippet(insert_text);
    let text = cap_text(expanded.trim_end().to_string(), cfg);
    if !text.contains('\n') {
        return None; // single-line stays with the popup
    }
    Some(Candidate {
        text,
        source: Source::LspSnippet,
        confidence: 0,
        grounding: 1.0,
        label: format!("snippet {label}"),
    })
}

/// Acceptance granularity slicing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accept {
    All,
    Line,
    Block,
    Word,
}

/// The slice of `text` accepted at this granularity, and the
/// remainder that stays as ghost (re-predicted after acceptance).
pub fn accept_slice(text: &str, how: Accept) -> (String, String) {
    match how {
        Accept::All => (text.to_string(), String::new()),
        Accept::Word => {
            let mut end = 0;
            let mut seen_word = false;
            for (i, c) in text.char_indices() {
                if c.is_alphanumeric() || c == '_' {
                    seen_word = true;
                } else if seen_word {
                    end = i;
                    break;
                }
                end = i + c.len_utf8();
            }
            if end == 0 {
                end = text.len();
            }
            (text[..end].to_string(), text[end..].to_string())
        }
        Accept::Line => match text.find('\n') {
            Some(at) => (text[..=at].to_string(), text[at + 1..].to_string()),
            None => (text.to_string(), String::new()),
        },
        Accept::Block => {
            // Up to and including the first blank-line boundary, or
            // the line that closes the first opened delimiter block.
            let mut depth = 0i64;
            let mut opened = false;
            let mut offset = 0;
            for line in text.split_inclusive('\n') {
                offset += line.len();
                for c in line.chars() {
                    match c {
                        '{' | '(' | '[' => {
                            depth += 1;
                            opened = true;
                        }
                        '}' | ')' | ']' => depth -= 1,
                        _ => {}
                    }
                }
                if line.trim().is_empty() && offset > 1 {
                    break;
                }
                if opened && depth <= 0 {
                    break;
                }
            }
            if offset == 0 || offset >= text.len() {
                (text.to_string(), String::new())
            } else {
                (text[..offset].to_string(), text[offset..].to_string())
            }
        }
    }
}

/// Context-hash candidate cache with TTL + capacity (LRU-ish: oldest
/// evicted first). Speculative prefetch fills it before the caret
/// arrives; hits render instantly.
pub struct Cache {
    entries: Vec<(u64, Instant, Vec<Candidate>)>,
    pub hits: u64,
    pub misses: u64,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            hits: 0,
            misses: 0,
        }
    }
}

impl Cache {
    pub fn get(&mut self, key: u64, ttl: Duration) -> Option<Vec<Candidate>> {
        let now = Instant::now();
        self.entries
            .retain(|(_, at, _)| now.duration_since(*at) <= ttl);
        match self.entries.iter().position(|(k, _, _)| *k == key) {
            Some(i) => {
                self.hits += 1;
                let entry = self.entries.remove(i);
                let value = entry.2.clone();
                self.entries.push(entry);
                Some(value)
            }
            None => {
                self.misses += 1;
                None
            }
        }
    }
    pub fn put(&mut self, key: u64, value: Vec<Candidate>, cap: usize) {
        self.entries.retain(|(k, _, _)| *k != key);
        self.entries.push((key, Instant::now(), value));
        while self.entries.len() > cap.max(1) {
            self.entries.remove(0);
        }
    }
}

/// Real counted telemetry. Displayed in status/panel; also feeds
/// historical-acceptance ranking.
#[derive(Clone, Debug, Default)]
pub struct Telemetry {
    pub shown: HashMap<Source, u64>,
    pub accepted: HashMap<Source, u64>,
    pub dismissed: u64,
    pub suppressed_low_confidence: u64,
    pub latency_ms: Vec<u64>,
    pub grounding_sum: f64,
    pub grounding_n: u64,
    pub last_unavailable: String,
}

impl Telemetry {
    pub fn record_shown(&mut self, c: &Candidate, latency: Duration) {
        *self.shown.entry(c.source).or_default() += 1;
        self.grounding_sum += c.grounding as f64;
        self.grounding_n += 1;
        self.latency_ms.push(latency.as_millis() as u64);
        if self.latency_ms.len() > 200 {
            self.latency_ms.remove(0);
        }
    }
    pub fn record_accepted(&mut self, source: Source) {
        *self.accepted.entry(source).or_default() += 1;
    }
    pub fn history(&self) -> HashMap<Source, (u64, u64)> {
        self.shown
            .iter()
            .map(|(s, shown)| (*s, (*shown, *self.accepted.get(s).unwrap_or(&0))))
            .collect()
    }
    pub fn acceptance_rate(&self) -> f32 {
        let shown: u64 = self.shown.values().sum();
        let accepted: u64 = self.accepted.values().sum();
        if shown == 0 {
            0.0
        } else {
            accepted as f32 / shown as f32
        }
    }
    pub fn median_latency_ms(&self) -> u64 {
        if self.latency_ms.is_empty() {
            return 0;
        }
        let mut v = self.latency_ms.clone();
        v.sort_unstable();
        v[v.len() / 2]
    }
    pub fn grounding_rate(&self) -> f32 {
        if self.grounding_n == 0 {
            0.0
        } else {
            (self.grounding_sum / self.grounding_n as f64) as f32
        }
    }
    pub fn summary_lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "shown {} · accepted {} ({:.0}%) · dismissed {} · suppressed {}",
            self.shown.values().sum::<u64>(),
            self.accepted.values().sum::<u64>(),
            self.acceptance_rate() * 100.0,
            self.dismissed,
            self.suppressed_low_confidence,
        )];
        lines.push(format!(
            "median latency {} ms · identifier grounding {:.0}%",
            self.median_latency_ms(),
            self.grounding_rate() * 100.0
        ));
        let mut sources: Vec<Source> = self.shown.keys().copied().collect();
        sources.sort_by_key(|s| s.label());
        for s in sources {
            let shown = self.shown[&s];
            let accepted = *self.accepted.get(&s).unwrap_or(&0);
            lines.push(format!("  {}: {accepted}/{shown} accepted", s.label()));
        }
        if !self.last_unavailable.is_empty() {
            lines.push(format!("last unavailable: {}", self.last_unavailable));
        }
        lines
    }
}

/// Parse a configured key spec ("Tab", "Alt+Enter", "Ctrl+Alt+Enter",
/// "Alt+]", "Esc", "Alt+\\") into (ctrl, alt, shift, key-name).
pub fn parse_key_spec(spec: &str) -> Option<(bool, bool, bool, String)> {
    let spec = spec.trim();
    if spec.is_empty() {
        return None;
    }
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut key = String::new();
    for part in spec.split('+') {
        match part.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" => alt = true,
            "shift" => shift = true,
            other => key = other.to_string(),
        }
    }
    (!key.is_empty()).then_some((ctrl, alt, shift, key))
}

/// Offline eval scoring: exact match, near match (normalised line
/// overlap), grounding. Used by tools/completion-eval.py mirror and
/// unit tests; numbers go in the ledger, defaults follow evidence.
pub fn eval_score(predicted: &str, held_out: &str, known: &HashSet<String>) -> (bool, f32, f32) {
    let norm = |s: &str| -> Vec<String> {
        s.lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect()
    };
    let (p, h) = (norm(predicted), norm(held_out));
    let exact = p == h;
    let overlap = if h.is_empty() {
        0.0
    } else {
        h.iter().filter(|l| p.contains(l)).count() as f32 / h.len() as f32
    };
    (exact, overlap, grounding(predicted, known))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(prefix: &str, suffix: &str) -> Context {
        Context {
            language: "rust".into(),
            prefix: prefix.into(),
            suffix: suffix.into(),
            line_prefix: prefix.lines().last().unwrap_or("").into(),
            indent: "    ".into(),
            identifiers: identifiers_in(&format!("{prefix} {suffix}"))
                .into_iter()
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn fim_prompt_uses_qwen_tokens_and_budget() {
        let c = ctx("fn main() {\n    let x = ", "\n}");
        let cfg = MultilineCompletionConfig::default();
        let p = fim_prompt(&c, &cfg, ModelTier::Tiny);
        assert!(p.starts_with("<|fim_prefix|>"));
        assert!(p.contains("<|fim_suffix|>"));
        assert!(p.ends_with("<|fim_middle|>"));
        assert!(p.len() < 5000);
    }

    #[test]
    fn clean_output_cuts_stops_and_suffix_overlap() {
        let c = ctx("fn f() {\n    ", "\n}\n");
        let cfg = MultilineCompletionConfig::default();
        let out = clean_model_output("let y = 1;\n}\nfn g() {}", &c, &cfg).unwrap();
        assert_eq!(out, "let y = 1;");
    }

    #[test]
    fn grounding_punishes_hallucinated_names() {
        let known: HashSet<String> = ["compute_total".to_string()].into_iter().collect();
        assert!(grounding("compute_total(items)", &known) > 0.4);
        assert!(grounding("frobnicate_widget(zorp)", &known) < 0.1);
    }

    #[test]
    fn rank_suppresses_low_confidence() {
        let c = ctx("fn f() {\n    ", "\n}");
        let mut cfg = MultilineCompletionConfig::default();
        cfg.min_confidence = 95;
        let cand = vec![Candidate {
            text: "unknown_fn(unknown_arg)".into(),
            source: Source::LocalModel,
            confidence: 0,
            grounding: 0.0,
            label: String::new(),
        }];
        assert!(rank(cand, &c, &cfg, &HashMap::new()).is_empty());
    }

    #[test]
    fn structure_closes_open_block() {
        let c = ctx("fn f() {\n    if x {\n        work();\n    ", "");
        let cfg = MultilineCompletionConfig::default();
        let out = structure_candidates(&c, &cfg);
        assert!(out.iter().any(|c| c.text.contains('}')));
    }

    #[test]
    fn pattern_continues_repeated_rows() {
        let c = ctx("let a1 = f(1);\nlet a2 = f(2);\n", "");
        let cfg = MultilineCompletionConfig::default();
        let out = pattern_candidates(&c, &cfg);
        assert_eq!(out.len(), 1);
        assert!(out[0].text.contains('3'));
    }

    #[test]
    fn accept_slices() {
        let text = "let x = 1;\nlet y = 2;\n\nlet z = 3;";
        assert_eq!(accept_slice(text, Accept::Line).0, "let x = 1;\n");
        assert_eq!(accept_slice(text, Accept::Word).0, "let");
        assert!(accept_slice(text, Accept::Block).0.contains("let y"));
        assert_eq!(accept_slice(text, Accept::All).1, "");
    }

    #[test]
    fn presets_and_language_overrides() {
        let mut cfg = MultilineCompletionConfig::preset("aggressive");
        assert_eq!(cfg.max_lines, 30);
        cfg.language_overrides
            .insert("markdown".into(), "off".into());
        cfg.language_overrides
            .insert("rust".into(), "max_lines=5".into());
        assert!(cfg.for_language("markdown").is_none());
        assert_eq!(cfg.for_language("rust").unwrap().max_lines, 5);
        cfg.max_lines = 99;
        cfg.reconcile_preset();
        assert_eq!(cfg.preset, "custom");
    }

    #[test]
    fn key_specs_parse() {
        assert_eq!(
            parse_key_spec("Ctrl+Alt+Enter"),
            Some((true, true, false, "enter".into()))
        );
        assert_eq!(
            parse_key_spec("Tab"),
            Some((false, false, false, "tab".into()))
        );
        assert_eq!(parse_key_spec(""), None);
    }

    #[test]
    fn eval_score_measures_overlap() {
        let known: HashSet<String> = HashSet::new();
        let (exact, overlap, _) = eval_score("a();\nb();", "a();\nc();", &known);
        assert!(!exact);
        assert_eq!(overlap, 0.5);
    }
}

/// One in-flight model request result (streaming partials included).
pub enum ModelEvent {
    Partial {
        generation: u64,
        revision: u64,
        source: Source,
        text: String,
    },
    Done {
        generation: u64,
        revision: u64,
        source: Source,
        result: Result<String, String>,
        latency: Duration,
    },
}

/// Live ghost state shared by both surfaces (rendering reads this;
/// only App methods mutate it).
pub struct GhostState {
    pub candidates: Vec<Candidate>,
    pub selected: usize,
    /// Anchor: path, line, col, buffer revision the ghost belongs to.
    pub anchor: Option<(String, usize, usize, u64)>,
    pub due: Option<Instant>,
    pub generation: u64,
    pub rx: Option<std::sync::mpsc::Receiver<ModelEvent>>,
    pub cache: Cache,
    pub telemetry: Telemetry,
    pub recent_edits: Vec<(String, String)>,
    /// Last buffer snapshot around the caret for edit-trajectory diffs.
    pub snapshot: Option<(String, String)>,
    pub shown_at: Option<Instant>,
    pub streaming: bool,
    pub unavailable: String,
    pub last_latency: Duration,
    pub pending_ctx: Option<Context>,
}

impl Default for GhostState {
    fn default() -> Self {
        Self {
            candidates: Vec::new(),
            selected: 0,
            anchor: None,
            due: None,
            generation: 0,
            rx: None,
            cache: Cache::default(),
            telemetry: Telemetry::default(),
            recent_edits: Vec::new(),
            snapshot: None,
            shown_at: None,
            streaming: false,
            unavailable: String::new(),
            last_latency: Duration::ZERO,
            pending_ctx: None,
        }
    }
}

impl GhostState {
    pub fn current(&self) -> Option<&Candidate> {
        self.candidates.get(self.selected)
    }
    pub fn visible(&self) -> bool {
        self.current().is_some()
    }
    pub fn clear(&mut self) {
        self.candidates.clear();
        self.selected = 0;
        self.anchor = None;
        self.streaming = false;
        self.shown_at = None;
    }
    /// Status-bar segment: source, confidence, alternatives, latency.
    pub fn status_segment(&self, cfg: &MultilineCompletionConfig) -> Option<String> {
        let c = self.current()?;
        let mut s = format!("✦ {}", c.source.label());
        if cfg.show_confidence {
            s.push_str(&format!(" {}%", c.confidence));
        }
        if self.candidates.len() > 1 {
            s.push_str(&format!(" {}/{}", self.selected + 1, self.candidates.len()));
        }
        if self.streaming {
            s.push_str(" …");
        } else if self.last_latency.as_millis() > 0 {
            s.push_str(&format!(" {}ms", self.last_latency.as_millis()));
        }
        Some(s)
    }
}

// ---------- Round 40: predictive-block accept gesture + ghost paint ----------
// The decipher predictive ghost (ai_decipher::predictive_ghost_block) and
// model candidates share this state: surfaces paint `paint_model()` and
// route accept/dismiss/typing gestures here; only the returned insert
// text touches the buffer (caller applies it, advancing revision).

/// One painted ghost row: first row is inline at the caret, the rest
/// are virtual rows below. `dimmed` is always true — ghost never paints
/// as real text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhostPaintLine {
    pub text: String,
    pub inline_at_caret: bool,
    pub dimmed: bool,
}

/// Result of an accept gesture: text to insert at the anchor, and
/// whether a remainder ghost stays live for the next gesture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhostAcceptance {
    pub insert: String,
    pub remainder_live: bool,
    pub source: Source,
}

impl GhostState {
    /// Inline ghost paint model for both surfaces (empty = paint none).
    pub fn paint_model(&self) -> Vec<GhostPaintLine> {
        let Some(c) = self.current() else { return Vec::new() };
        c.text
            .split('\n')
            .enumerate()
            .map(|(i, l)| GhostPaintLine {
                text: l.to_string(),
                inline_at_caret: i == 0,
                dimmed: true,
            })
            .collect()
    }

    /// Accept full/word/line/block. Partial accepts keep the remainder
    /// as the live ghost (anchor revision bumped by caller after the
    /// insert lands); full accept clears. Records telemetry once.
    pub fn accept_gesture(&mut self, how: Accept) -> Option<GhostAcceptance> {
        let c = self.current()?.clone();
        let (insert, remainder) = accept_slice(&c.text, how);
        if insert.is_empty() {
            return None;
        }
        self.telemetry.record_accepted(c.source);
        let remainder_live = !remainder.is_empty();
        if remainder_live {
            if let Some(cur) = self.candidates.get_mut(self.selected) {
                cur.text = remainder;
            }
            // Other candidates predicted the old caret: stale now.
            let keep = self.candidates[self.selected].clone();
            self.candidates = vec![keep];
            self.selected = 0;
        } else {
            self.clear();
        }
        Some(GhostAcceptance { insert, remainder_live, source: c.source })
    }

    /// Dismiss gesture (Esc): clears and counts, returns whether a
    /// ghost was actually showing (so Esc falls through otherwise).
    pub fn dismiss_gesture(&mut self) -> bool {
        if !self.visible() {
            return false;
        }
        self.telemetry.dismissed += 1;
        self.clear();
        true
    }

    /// Stale-on-type invalidation. Typing exactly the ghost's next
    /// chars shrinks it (still predictive); any other edit, or a
    /// revision that is not the anchor's successor, kills it.
    /// Returns true while a ghost remains live.
    pub fn on_typed(&mut self, typed: &str, new_revision: u64) -> bool {
        let Some((_, _, _, anchor_rev)) = self.anchor.clone() else {
            return self.visible();
        };
        if new_revision != anchor_rev && new_revision != anchor_rev + 1 {
            self.clear();
            return false;
        }
        let Some(c) = self.current().cloned() else { return false };
        if !typed.is_empty() && c.text.starts_with(typed) {
            let rest = c.text[typed.len()..].to_string();
            if rest.is_empty() {
                self.clear();
                return false;
            }
            if let Some(cur) = self.candidates.get_mut(self.selected) {
                cur.text = rest;
            }
            if let Some(a) = &mut self.anchor {
                a.3 = new_revision;
            }
            true
        } else if typed.is_empty() {
            true // caret move without edit: caller re-anchors or clears
        } else {
            self.clear();
            false
        }
    }
}

#[cfg(test)]
mod ghost_gesture_tests {
    use super::*;

    fn state(text: &str) -> GhostState {
        let mut g = GhostState::default();
        g.candidates.push(Candidate {
            text: text.into(),
            source: Source::Structure,
            confidence: 90,
            grounding: 1.0,
            label: "predictive block".into(),
        });
        g.anchor = Some(("a.rs".into(), 3, 4, 7));
        g
    }

    #[test]
    fn paint_accept_word_line_full_and_dismiss() {
        let mut g = state("let x = 1;\nlet y = 2;\n");
        let paint = g.paint_model();
        assert_eq!(paint.len(), 3);
        assert!(paint[0].inline_at_caret && paint.iter().all(|p| p.dimmed));
        let a = g.accept_gesture(Accept::Word).unwrap();
        assert_eq!(a.insert, "let");
        assert!(a.remainder_live && g.visible());
        let a = g.accept_gesture(Accept::Line).unwrap();
        assert_eq!(a.insert, " x = 1;\n");
        assert!(g.dismiss_gesture());
        assert!(!g.visible() && !g.dismiss_gesture());
        assert_eq!(g.telemetry.dismissed, 1);
        let mut g = state("done();");
        assert!(!g.accept_gesture(Accept::All).unwrap().remainder_live);
        assert!(!g.visible());
    }

    #[test]
    fn typing_shrinks_matching_ghost_and_kills_stale() {
        let mut g = state("println!();");
        assert!(g.on_typed("print", 8));
        assert_eq!(g.current().unwrap().text, "ln!();");
        assert!(!g.on_typed("x", 9)); // diverges
        let mut g = state("abc");
        assert!(!g.on_typed("a", 99)); // revision jumped: stale
        assert!(!g.visible());
    }
}
