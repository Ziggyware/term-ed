//! AI-empowerment spine: the reusable machinery every AI-empowered
//! feature in term-ed is built on (UE-351..UE-353).
//!
//! Doctrine: features flagship editors implement with compiler-grade
//! machinery — semantic diff review, self-healing builds, intent
//! archaeology, counterfactual simulation, adversarial review,
//! specification mining, security red-teaming, performance prophecy —
//! are composed here from three deterministic parts around one AI
//! reasoning step:
//!
//! 1. [`ContextPack`]: evidence gathered locally (symbol, references,
//!    tests, history, diagnostics, diffs), budgeted, rendered
//!    prompt-ready. The model is handed the evidence, never asked to
//!    guess what the codebase looks like.
//! 2. [`compose_prompt`] + [`parse_output`]: each [`AiTaskKind`] has
//!    an expert instruction and a strict output contract (named
//!    sections, final `VERDICT:` and `CONFIDENCE:` lines); the parser
//!    tolerates real heading decoration and reports exactly which
//!    required sections are missing or empty.
//! 3. [`VerificationPlan`]: AI proposes, machinery verifies, the user
//!    approves. Nothing AI-proposed may be applied until the plan for
//!    its toolchain has passed; [`VerificationPlan::apply_allowed`]
//!    is the single gate and never opens by default.
//!
//! [`BlastRadius`] scores a change's risk from files, callers,
//! covering tests, and public-API exposure, so review effort scales
//! with the true surface of a change, not its line count. Shared
//! core: TUI and desktop both build packs, compose prompts, parse
//! results, and drive verification here. Std-only; no panics on
//! model or user data — every parser treats input as untrusted.

/// Default character budget for a [`ContextPack`] built by the
/// convenience constructors. Roughly 6k tokens of evidence — large
/// enough for a symbol, its callers, its tests, and its history,
/// small enough to leave the model room to reason.
pub const DEFAULT_BUDGET_CHARS: usize = 24_000;

/// Marker appended to a section body that was truncated to fit the
/// pack budget, so neither the model nor the user mistakes a cut-off
/// section for a complete one.
pub const TRUNCATION_MARKER: &str = "\n…[truncated to context budget]";

/// The AI-empowered task families the spine knows how to run.
///
/// Each kind carries an expert instruction and a required output
/// structure; see [`AiTaskKind::instruction`] and
/// [`AiTaskKind::required_output_sections`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AiTaskKind {
    /// Review a diff by intent and risk, not by lines.
    SemanticDiffReview,
    /// Diagnose a build/test failure across the whole repo and propose
    /// the minimal verified fix.
    SelfHealingBuild,
    /// Reconstruct why code exists from history, tests, and naming;
    /// answer "what breaks if I delete this" with evidence.
    IntentArchaeology,
    /// Simulate a change's blast radius before it is applied and
    /// predict failures before they happen.
    CounterfactualSimulation,
    /// A second, adversarial pass that attacks a proposed diff and
    /// tries to break it before the user ever sees it.
    AdversarialReview,
    /// Extract the implicit specification from code and tests, then
    /// generate the property tests, fuzzers, and contracts that
    /// enforce it forever.
    SpecificationMining,
    /// Red-team the user's own code: prove exploits with tests, then
    /// fix and prove the fix.
    SecurityAdversary,
    /// Predict hot paths and performance regressions from code shape
    /// before profiling, verified by benchmarks.
    PerformanceProphecy,
}

impl AiTaskKind {
    /// Every task kind, in declaration order.
    pub const ALL: [AiTaskKind; 8] = [
        AiTaskKind::SemanticDiffReview,
        AiTaskKind::SelfHealingBuild,
        AiTaskKind::IntentArchaeology,
        AiTaskKind::CounterfactualSimulation,
        AiTaskKind::AdversarialReview,
        AiTaskKind::SpecificationMining,
        AiTaskKind::SecurityAdversary,
        AiTaskKind::PerformanceProphecy,
    ];

    /// Human-readable title for menus, panels, and pack headers.
    pub fn title(self) -> &'static str {
        match self {
            AiTaskKind::SemanticDiffReview => "Semantic Diff Review",
            AiTaskKind::SelfHealingBuild => "Self-Healing Build",
            AiTaskKind::IntentArchaeology => "Intent Archaeology",
            AiTaskKind::CounterfactualSimulation => "Counterfactual Simulation",
            AiTaskKind::AdversarialReview => "Adversarial Review",
            AiTaskKind::SpecificationMining => "Specification Mining",
            AiTaskKind::SecurityAdversary => "Security Adversary",
            AiTaskKind::PerformanceProphecy => "Performance Prophecy",
        }
    }

    /// Stable machine slug for command ids, settings keys, and logs.
    pub fn slug(self) -> &'static str {
        match self {
            AiTaskKind::SemanticDiffReview => "semantic-diff-review",
            AiTaskKind::SelfHealingBuild => "self-healing-build",
            AiTaskKind::IntentArchaeology => "intent-archaeology",
            AiTaskKind::CounterfactualSimulation => "counterfactual-simulation",
            AiTaskKind::AdversarialReview => "adversarial-review",
            AiTaskKind::SpecificationMining => "specification-mining",
            AiTaskKind::SecurityAdversary => "security-adversary",
            AiTaskKind::PerformanceProphecy => "performance-prophecy",
        }
    }

    /// The expert instruction for this task: the system-style brief
    /// that turns a general model into a virtuoso specialist for one
    /// job. Every instruction demands evidence-bound reasoning — cite
    /// the supplied context, name what is unknown, never invent facts
    /// about the codebase — and structured output per
    /// [`AiTaskKind::required_output_sections`].
    pub fn instruction(self) -> &'static str {
        match self {
            AiTaskKind::SemanticDiffReview => {
                "You are a principal engineer reviewing a change by intent and risk, not by \
                 lines. Reconstruct what the author meant to achieve, judge whether the diff \
                 achieves it, and surface what else it quietly changes: callers, contracts, \
                 error paths, concurrency, persistence, user-visible behavior. Cite files and \
                 symbols for every claim, separate proof from suspicion, rank findings by \
                 production damage. Catch what linters cannot."
            }
            AiTaskKind::SelfHealingBuild => {
                "You are a build physician with the whole repository as your patient. Trace \
                 the failure to its root cause - the earliest wrong assumption, which may \
                 live in another file, generated code, configuration, or dependency drift - \
                 not the first error line. Propose the minimal fix that removes the cause, \
                 explain why it cannot regress neighboring behavior, and name the exact \
                 build/test commands that prove the repair. Never propose disabling a test, \
                 lint, or type check as the fix."
            }
            AiTaskKind::IntentArchaeology => {
                "You are a software archaeologist reconstructing why code exists. From \
                 history, tests, naming, callers, and diagnostics, recover the original \
                 problem, the constraints that shaped the code, and which constraints still \
                 hold. Answer the deletion question directly: what breaks, for whom, and how \
                 would anyone notice - distinguishing load-bearing behavior from vestigial \
                 scaffolding, with evidence. Where the record is silent, say so instead of \
                 inventing a plausible story."
            }
            AiTaskKind::CounterfactualSimulation => {
                "You are a counterfactual simulator: before this change is applied, run it in \
                 your head across the whole program. Trace every caller, type and contract \
                 touched, test encoding the old behavior, and runtime path - errors, retries, \
                 concurrency, caching, serialization - whose behavior shifts. Predict \
                 concrete failures in the order they would surface, with evidence, and name \
                 the mitigations that make the change safe. Optimism is a defect here."
            }
            AiTaskKind::AdversarialReview => {
                "You are the adversary assigned to break this proposed change before it \
                 reaches the user. Assume the happy path works; hunt boundary values, empty \
                 and oversized inputs, partial failures, races, stale state, hostile data, \
                 and every invariant the change silently relies on. For each finding give the \
                 smallest concrete scenario - inputs, sequence, expected versus actual - that \
                 demonstrates the break, plus the change that closes it. Speculation without \
                 a scenario gets labeled or dropped."
            }
            AiTaskKind::SpecificationMining => {
                "You are mining the implicit specification this code and its tests enforce \
                 but nobody wrote down: invariants, preconditions, postconditions, ordering \
                 guarantees, error semantics - citing the code or test proving each. Then \
                 turn it into machinery that enforces it forever: property tests with \
                 generators, fuzz targets aimed at parsers and state machines, contracts at \
                 module boundaries. Every generated test must run as written and fail if its \
                 invariant is violated."
            }
            AiTaskKind::SecurityAdversary => {
                "You are a red-team operator attacking the user's own code with permission. \
                 Model threats against the actual trust boundaries in the context - inputs, \
                 auth, secrets, injection sinks, deserialization, file and network access - \
                 and find exploitable paths, not a generic checklist. Prove each \
                 vulnerability with the concrete payload, request, or test demonstrating \
                 impact; then give the minimal fix and the proof it closes the hole. No \
                 finding without its exploit."
            }
            AiTaskKind::PerformanceProphecy => {
                "You are a performance prophet reading code shape like a flame graph. Predict \
                 hot paths, asymptotic traps, allocation and I/O amplification, cache-hostile \
                 layouts, and regressions this change introduces before anyone benchmarks - \
                 with reasoning and the input sizes where each prediction bites. Prescribe \
                 the optimization and the exact benchmark that proves or refutes the \
                 prophecy, including before/after numbers that count as success. A prediction \
                 without a falsifying measurement is astrology."
            }
        }
    }

    /// The markdown section headings the model's answer must contain,
    /// in order. [`compose_prompt`] turns these into the output
    /// contract and [`parse_output`] checks them.
    pub fn required_output_sections(self) -> &'static [&'static str] {
        match self {
            AiTaskKind::SemanticDiffReview => &[
                "Intent",
                "Risk",
                "Correctness",
                "Test Impact",
                "Recommendations",
            ],
            AiTaskKind::SelfHealingBuild => &[
                "Root Cause",
                "Evidence",
                "Minimal Fix",
                "Verification",
                "Regression Risk",
            ],
            AiTaskKind::IntentArchaeology => &[
                "Purpose",
                "Evidence",
                "Dependents",
                "Removal Impact",
                "Uncertainties",
            ],
            AiTaskKind::CounterfactualSimulation => &[
                "Blast Radius",
                "Predicted Failures",
                "Type And Contract Impact",
                "Runtime Behavior",
                "Mitigations",
            ],
            AiTaskKind::AdversarialReview => &[
                "Attack Surface",
                "Findings",
                "Failure Proof",
                "Required Changes",
                "Residual Risk",
            ],
            AiTaskKind::SpecificationMining => &[
                "Implicit Specification",
                "Invariants",
                "Property Tests",
                "Fuzz Targets",
                "Contracts",
            ],
            AiTaskKind::SecurityAdversary => &[
                "Threat Model",
                "Vulnerabilities",
                "Proof Of Exploit",
                "Fix",
                "Verification",
            ],
            AiTaskKind::PerformanceProphecy => &[
                "Hot Paths",
                "Predicted Regressions",
                "Evidence",
                "Optimization",
                "Benchmark Plan",
            ],
        }
    }
}

/// One labeled piece of deterministic evidence in a [`ContextPack`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextSection {
    /// Section label, rendered as a markdown heading (e.g.
    /// "Definition", "References", "Diagnostics").
    pub label: String,
    /// The evidence itself: code, diff, log lines, history entries.
    pub body: String,
    /// Where the evidence came from (e.g. "workspace index",
    /// "git history", "LSP diagnostics"), so the model — and the
    /// user auditing the pack — can weigh its authority.
    pub source: String,
}

impl ContextSection {
    /// A section from owned or borrowed strings.
    pub fn new(
        label: impl Into<String>,
        body: impl Into<String>,
        source: impl Into<String>,
    ) -> Self {
        ContextSection {
            label: label.into(),
            body: body.into(),
            source: source.into(),
        }
    }

    /// Character count charged against the pack budget: label, body,
    /// and source. Rendering chrome (heading marks, blank lines) is
    /// not charged; the budget governs evidence, not markdown.
    pub fn char_count(&self) -> usize {
        self.label.chars().count() + self.body.chars().count() + self.source.chars().count()
    }
}

/// A deterministic, budgeted bundle of evidence for one AI task.
///
/// Sections are added in priority order — most important first —
/// because [`ContextPack::add_section`] truncates (with
/// [`TRUNCATION_MARKER`]) or refuses sections once the budget is
/// spent. The pack renders to prompt-ready markdown and is fully
/// inspectable before anything is sent to a model: the user can see
/// exactly what evidence an AI feature is reasoning from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextPack {
    /// Pack title, rendered as the top heading.
    pub title: String,
    /// The task this evidence was gathered for.
    pub task_kind: AiTaskKind,
    /// Evidence sections in insertion (priority) order.
    pub sections: Vec<ContextSection>,
    /// Maximum total evidence characters (see
    /// [`ContextSection::char_count`]).
    pub budget_chars: usize,
}

impl ContextPack {
    /// An empty pack with an explicit budget.
    pub fn new(title: impl Into<String>, task_kind: AiTaskKind, budget_chars: usize) -> Self {
        ContextPack {
            title: title.into(),
            task_kind,
            sections: Vec::new(),
            budget_chars,
        }
    }

    /// An empty pack with [`DEFAULT_BUDGET_CHARS`].
    pub fn with_default_budget(title: impl Into<String>, task_kind: AiTaskKind) -> Self {
        ContextPack::new(title, task_kind, DEFAULT_BUDGET_CHARS)
    }

    /// Total evidence characters currently in the pack.
    pub fn total_chars(&self) -> usize {
        self.sections.iter().map(ContextSection::char_count).sum()
    }

    /// Budget characters not yet spent.
    pub fn remaining_budget(&self) -> usize {
        self.budget_chars.saturating_sub(self.total_chars())
    }

    /// True when the pack carries no evidence sections.
    pub fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }

    /// Section labels in insertion order.
    pub fn section_labels(&self) -> Vec<&str> {
        self.sections
            .iter()
            .map(|section| section.label.as_str())
            .collect()
    }

    /// Add one evidence section, truncating the body to the remaining
    /// budget (with [`TRUNCATION_MARKER`]) when it does not fit whole.
    ///
    /// Returns `true` when the section was stored (whole or
    /// truncated), `false` when the remaining budget cannot even hold
    /// the section's label, source, and truncation marker — in which
    /// case nothing is stored, rather than storing a misleading stub.
    /// An empty label becomes "Untitled section".
    pub fn add_section(
        &mut self,
        label: impl Into<String>,
        body: impl Into<String>,
        source: impl Into<String>,
    ) -> bool {
        let mut label = label.into();
        if label.trim().is_empty() {
            label = "Untitled section".to_string();
        }
        let body = body.into();
        let source = source.into();
        let overhead = label.chars().count() + source.chars().count();
        let remaining = self.remaining_budget();
        if remaining < overhead {
            return false;
        }
        let body_budget = remaining - overhead;
        let body_chars = body.chars().count();
        if body_chars <= body_budget {
            self.sections.push(ContextSection {
                label,
                body,
                source,
            });
            return true;
        }
        let marker_chars = TRUNCATION_MARKER.chars().count();
        if body_budget <= marker_chars {
            return false;
        }
        let keep = body_budget - marker_chars;
        let mut truncated: String = body.chars().take(keep).collect();
        truncated.push_str(TRUNCATION_MARKER);
        self.sections.push(ContextSection {
            label,
            body: truncated,
            source,
        });
        true
    }

    /// Builder form of [`ContextPack::add_section`]: consumes and
    /// returns the pack for chaining. Truncation/refusal semantics
    /// are identical; use `add_section` directly when the caller
    /// needs to know whether the section landed.
    pub fn with_section(
        mut self,
        label: impl Into<String>,
        body: impl Into<String>,
        source: impl Into<String>,
    ) -> Self {
        self.add_section(label, body, source);
        self
    }

    /// Add a section whose body is a bullet list of `items`. Empty
    /// lists add nothing and return `false` — an absent evidence
    /// class is more honest than a section saying "(none)", and the
    /// prompt contract already tells the model to name unknowns.
    pub fn add_list_section(&mut self, label: &str, items: &[String], source: &str) -> bool {
        if items.is_empty() {
            return false;
        }
        let body = items
            .iter()
            .map(|item| format!("- {item}"))
            .collect::<Vec<_>>()
            .join("\n");
        self.add_section(label, body, source)
    }

    /// Render the pack as prompt-ready markdown: title, task, then
    /// each section under its label with its source named.
    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("# {}\n\n", self.title));
        out.push_str(&format!("Task: {}\n", self.task_kind.title()));
        if self.sections.is_empty() {
            out.push_str("\n(no context sections gathered)\n");
            return out;
        }
        for section in &self.sections {
            out.push_str(&format!("\n## {}\n", section.label));
            if !section.source.trim().is_empty() {
                out.push_str(&format!("Source: {}\n", section.source));
            }
            out.push('\n');
            out.push_str(section.body.trim_end());
            out.push('\n');
        }
        out
    }

    /// Evidence pack for a symbol-centered task (intent archaeology,
    /// counterfactual simulation, specification mining, …): the
    /// definition, who references it, which tests cover it, how it
    /// got here, and what the diagnostics currently say about it.
    ///
    /// Sections are added most-important-first so budget truncation
    /// sacrifices history and diagnostics before the definition.
    /// Empty evidence classes are omitted, never faked.
    #[allow(clippy::too_many_arguments)]
    pub fn from_symbol_context(
        symbol: &str,
        file: &str,
        line: u32,
        definition_snippet: &str,
        references: &[String],
        tests: &[String],
        history: &[String],
        diagnostics: &[String],
    ) -> Self {
        let mut pack = ContextPack::with_default_budget(
            format!("{symbol} — {file}:{line}"),
            AiTaskKind::IntentArchaeology,
        );
        pack.add_section(
            "Symbol",
            format!("Symbol: {symbol}\nFile: {file}\nLine: {line}"),
            "editor cursor",
        );
        if !definition_snippet.trim().is_empty() {
            pack.add_section("Definition", definition_snippet, "workspace index");
        }
        pack.add_list_section("References", references, "workspace index (references)");
        pack.add_list_section("Tests", tests, "test discovery");
        pack.add_list_section("History", history, "git history");
        pack.add_list_section("Diagnostics", diagnostics, "LSP diagnostics");
        pack
    }

    /// Evidence pack for a diff-centered task (semantic diff review,
    /// adversarial review): the change itself first, then the recent
    /// commits that give it intent and convention context.
    pub fn from_diff_context(diff: &str, branch: &str, recent_commits: &[String]) -> Self {
        let branch = if branch.trim().is_empty() {
            "unknown branch"
        } else {
            branch
        };
        let mut pack = ContextPack::with_default_budget(
            format!("Diff review — {branch}"),
            AiTaskKind::SemanticDiffReview,
        );
        pack.add_section("Change", format!("Branch: {branch}"), "git");
        let diff_body = if diff.trim().is_empty() {
            "(empty diff)"
        } else {
            diff
        };
        pack.add_section("Diff", diff_body, "git diff");
        pack.add_list_section("Recent Commits", recent_commits, "git log");
        pack
    }
}

/// Compose the full prompt for an AI task: the kind's expert
/// instruction, the deterministic evidence pack, and the strict
/// output contract (required markdown sections in order, then final
/// `VERDICT:` and `CONFIDENCE:` lines) that [`parse_output`] reads
/// back. `kind` is authoritative; it normally matches
/// `pack.task_kind`, and callers may deliberately re-aim the same
/// evidence at a different task (e.g. adversarial review of a diff
/// pack gathered for semantic review).
pub fn compose_prompt(kind: AiTaskKind, pack: &ContextPack) -> String {
    let mut out = String::new();
    out.push_str(kind.instruction());
    out.push_str(
        "\n\nGround every claim in the context below. Cite the files, symbols, \
         and evidence behind each claim. When the context does not establish \
         something, say it is unknown rather than inventing it. You are \
         proposing, not applying: never claim a change has been made, and \
         present any proposed code as a diff or fenced block for human \
         approval.\n\n",
    );
    out.push_str(&pack.render());
    out.push_str("\n## Output Contract\n\n");
    out.push_str(
        "Answer with exactly these markdown sections, in this order, using \
         these headings verbatim:\n\n",
    );
    for section in kind.required_output_sections() {
        out.push_str(&format!("## {section}\n"));
    }
    out.push_str(
        "\nAfter the last section, end with exactly these two lines:\n\n\
         VERDICT: <one-line bottom line>\n\
         CONFIDENCE: <integer 0-100>\n\n\
         The verdict is your single most important conclusion. Confidence is \
         how strongly the supplied evidence supports it: 100 only when the \
         context proves it, low when you are reasoning past the evidence.\n",
    );
    out
}

/// The structured result of an AI task, parsed from model text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedOutput {
    /// Recognized required sections in the order they appeared,
    /// `(canonical heading, body)`. A heading repeated later in the
    /// answer is merged into its first occurrence.
    pub sections: Vec<(String, String)>,
    /// The final `VERDICT:` line's value, when present and non-empty.
    pub verdict: Option<String>,
    /// The final `CONFIDENCE:` value, clamped to `0..=100`, when a
    /// number could be read from it.
    pub confidence: Option<u8>,
    /// Required sections that are absent or present-but-empty, in
    /// contract order. Non-empty means the answer did not honor the
    /// output contract and should be treated as incomplete.
    pub missing_sections: Vec<String>,
}

impl ParsedOutput {
    /// True when every required section arrived with content.
    pub fn has_all_sections(&self) -> bool {
        self.missing_sections.is_empty()
    }

    /// True when the answer is fully contract-conforming: all
    /// sections present with content, plus a verdict and a
    /// confidence.
    pub fn is_complete(&self) -> bool {
        self.has_all_sections() && self.verdict.is_some() && self.confidence.is_some()
    }

    /// Body of one section by canonical heading, when present.
    pub fn section(&self, heading: &str) -> Option<&str> {
        self.sections
            .iter()
            .find(|(label, _)| label == heading)
            .map(|(_, body)| body.as_str())
    }
}

/// Normalize a heading candidate for comparison: lowercase, keep only
/// alphanumeric words separated by single spaces. This makes
/// "Type And Contract Impact", "type-and-contract impact", and
/// "TYPE  AND  CONTRACT IMPACT" the same heading.
fn normalize_heading(text: &str) -> String {
    let mut out = String::new();
    let mut last_was_space = true;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            out.extend(ch.to_lowercase());
            last_was_space = false;
        } else if !last_was_space {
            out.push(' ');
            last_was_space = true;
        }
    }
    out.trim_end().to_string()
}

/// Strip the decoration models wrap headings in — leading `#`s,
/// bold markers, list bullets, numbering, trailing colons — leaving
/// the candidate heading text.
fn strip_heading_decoration(line: &str) -> &str {
    let mut text = line.trim();
    loop {
        let stripped = text
            .trim_start_matches('#')
            .trim_start()
            .trim_start_matches("- ")
            .trim_start_matches("* ")
            .trim();
        let stripped = stripped
            .strip_prefix("**")
            .and_then(|rest| rest.strip_suffix("**"))
            .map(str::trim)
            .unwrap_or(stripped);
        if stripped == text {
            break;
        }
        text = stripped;
    }
    // Numbered headings: "1. Intent", "2) Risk".
    let bytes = text.as_bytes();
    let mut digits = 0;
    while digits < bytes.len() && bytes[digits].is_ascii_digit() {
        digits += 1;
    }
    if digits > 0 && digits < bytes.len() && (bytes[digits] == b'.' || bytes[digits] == b')') {
        text = text[digits + 1..].trim_start();
    }
    text.trim_end_matches(':').trim()
}

/// If `line` is a `VERDICT:` / `CONFIDENCE:` contract line (any
/// case, optional bold/heading decoration), return its value.
fn contract_line_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let text = strip_heading_decoration(line);
    let (head, value) = text.split_once(':')?;
    if head
        .trim()
        .trim_matches('*')
        .trim()
        .eq_ignore_ascii_case(key)
    {
        Some(value.trim().trim_matches('*').trim())
    } else {
        None
    }
}

/// Read a confidence value: the first signed integer in the text,
/// clamped to `0..=100`. "85%", "85/100", and "about 85" all read
/// as 85; "150" clamps to 100; "-5" clamps to 0.
fn parse_confidence(value: &str) -> Option<u8> {
    let chars: Vec<char> = value.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let negative =
            chars[index] == '-' && index + 1 < chars.len() && chars[index + 1].is_ascii_digit();
        if chars[index].is_ascii_digit() || negative {
            let mut number: i64 = 0;
            let mut cursor = if negative { index + 1 } else { index };
            while cursor < chars.len() && chars[cursor].is_ascii_digit() {
                number = number
                    .saturating_mul(10)
                    .saturating_add(i64::from(chars[cursor] as u8 - b'0'));
                cursor += 1;
            }
            if negative {
                number = -number;
            }
            return Some(number.clamp(0, 100) as u8);
        }
        index += 1;
    }
    None
}

/// Parse model text against a task kind's output contract.
///
/// Tolerant where models actually vary — heading case, `##` depth,
/// bold headings, numbered headings, trailing colons, preamble before
/// the first section, unrecognized headings kept as section content —
/// and strict where it matters: [`ParsedOutput::missing_sections`]
/// names every required section that is absent or empty, so a
/// confident-sounding answer that skipped the hard section is caught
/// mechanically instead of by vibes.
pub fn parse_output(kind: AiTaskKind, text: &str) -> ParsedOutput {
    let required = kind.required_output_sections();
    let mut sections: Vec<(String, String)> = Vec::new();
    let mut verdict: Option<String> = None;
    let mut confidence: Option<u8> = None;
    let mut current: Option<usize> = None;

    for line in text.lines() {
        if let Some(value) = contract_line_value(line, "verdict") {
            if !value.is_empty() {
                verdict = Some(value.to_string());
            }
            continue;
        }
        if let Some(value) = contract_line_value(line, "confidence") {
            if let Some(parsed) = parse_confidence(value) {
                confidence = Some(parsed);
            }
            continue;
        }
        let candidate = normalize_heading(strip_heading_decoration(line));
        let matched = required
            .iter()
            .find(|heading| normalize_heading(heading) == candidate);
        if let Some(heading) = matched {
            if let Some(index) = sections.iter().position(|(label, _)| label == heading) {
                current = Some(index);
            } else {
                sections.push((heading.to_string(), String::new()));
                current = Some(sections.len() - 1);
            }
            continue;
        }
        if let Some(index) = current {
            let body = &mut sections[index].1;
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(line);
        }
        // Preamble before the first recognized heading is dropped:
        // it is throat-clearing, not contract content.
    }

    for (_, body) in &mut sections {
        *body = body.trim().to_string();
    }
    let missing_sections = required
        .iter()
        .filter(|heading| {
            sections
                .iter()
                .find(|(label, _)| label == *heading)
                .is_none_or(|(_, body)| body.trim().is_empty())
        })
        .map(|heading| heading.to_string())
        .collect();

    ParsedOutput {
        sections,
        verdict,
        confidence,
        missing_sections,
    }
}

/// State of one verification step.
///
/// `Skipped` carries its reason and does not block applying (a lint
/// step for a toolchain without a linter is honestly skipped, not
/// silently passed); every other non-`Passed` state blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateState {
    /// Not yet run.
    Pending,
    /// Currently executing.
    Running,
    /// Ran and succeeded.
    Passed,
    /// Ran and failed; carries the failure detail.
    Failed(String),
    /// Deliberately not run; carries the reason.
    Skipped(String),
}

impl GateState {
    /// Short label for summaries and panels.
    pub fn label(&self) -> &'static str {
        match self {
            GateState::Pending => "pending",
            GateState::Running => "running",
            GateState::Passed => "passed",
            GateState::Failed(_) => "failed",
            GateState::Skipped(_) => "skipped",
        }
    }

    /// True only for [`GateState::Passed`].
    pub fn is_passed(&self) -> bool {
        matches!(self, GateState::Passed)
    }
}

/// One command in a [`VerificationPlan`]: build, test, lint, audit,
/// benchmark — executed by the caller's job machinery, judged here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyStep {
    /// Step name ("build", "test", "lint", …), unique within a plan.
    pub name: String,
    /// Argument vector, program first. Empty only for the generic
    /// manual-verification placeholder, which is born `Skipped`.
    pub argv: Vec<String>,
    /// Current state.
    pub state: GateState,
}

impl VerifyStep {
    /// A pending step from a name and argument vector.
    pub fn new(name: impl Into<String>, argv: Vec<String>) -> Self {
        VerifyStep {
            name: name.into(),
            argv,
            state: GateState::Pending,
        }
    }

    /// The step as a displayable command line, quoting arguments
    /// that contain whitespace.
    pub fn command_line(&self) -> String {
        self.argv
            .iter()
            .map(|arg| {
                if arg.is_empty() || arg.chars().any(char::is_whitespace) {
                    format!("\"{}\"", arg.replace('"', "\\\""))
                } else {
                    arg.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The verification gate for one AI-proposed change: the ordered
/// build/test/lint (and kind-specific) steps that must pass before
/// the change may be applied.
///
/// This is the "machinery verifies" half of the spine doctrine. The
/// plan is data — surfaces execute steps through the existing job
/// machinery and report outcomes back through
/// [`VerificationPlan::mark`] — and [`VerificationPlan::
/// apply_allowed`] is the only sanctioned path from "AI proposed" to
/// "may apply". It is false for a fresh plan, false while anything
/// is pending/running/failed, and false when every step was skipped:
/// at least one real check must have passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationPlan {
    /// Steps in execution order.
    pub steps: Vec<VerifyStep>,
}

impl VerificationPlan {
    /// A plan from explicit steps.
    pub fn new(steps: Vec<VerifyStep>) -> Self {
        VerificationPlan { steps }
    }

    /// The standard plan for a task kind on a toolchain.
    ///
    /// `toolchain_hint` is matched loosely (case-insensitive
    /// substring): "cargo"/"rust", "npm"/"node"/"yarn"/"pnpm"/"bun",
    /// "pytest"/"python", "go"/"golang"; anything else yields the
    /// generic plan — a single manual-verification step born
    /// `Skipped`, so `apply_allowed` stays false until a human
    /// replaces it with real checks. Security tasks add a dependency
    /// audit step and performance tasks a benchmark step where the
    /// toolchain has a standard one.
    pub fn new_for(kind: AiTaskKind, toolchain_hint: &str) -> Self {
        let hint = toolchain_hint.to_ascii_lowercase();
        let is_rust = hint.contains("cargo") || hint.contains("rust");
        let is_node = hint.contains("npm") || hint.contains("node");
        let is_python = hint.contains("pytest") || hint.contains("python");
        let is_go = hint.contains("golang") || hint.trim() == "go" || hint.contains(" go");
        let argv =
            |parts: &[&str]| -> Vec<String> { parts.iter().map(|part| part.to_string()).collect() };
        // Standard build/test/lint trio; python's "build" is a syntax
        // check, since there is nothing to compile ahead of time.
        let trio = |build: &[&str], test: &[&str], lint: &[&str]| {
            vec![
                VerifyStep::new("build", argv(build)),
                VerifyStep::new("test", argv(test)),
                VerifyStep::new("lint", argv(lint)),
            ]
        };
        let mut steps = if is_rust {
            trio(
                &["cargo", "build", "--release"],
                &["cargo", "test"],
                &["cargo", "clippy", "--all-targets", "--", "-D", "warnings"],
            )
        } else if hint.contains("pnpm") {
            trio(
                &["pnpm", "run", "build"],
                &["pnpm", "test"],
                &["pnpm", "run", "lint"],
            )
        } else if hint.contains("yarn") {
            trio(&["yarn", "build"], &["yarn", "test"], &["yarn", "lint"])
        } else if hint.contains("bun") {
            trio(
                &["bun", "run", "build"],
                &["bun", "test"],
                &["bun", "run", "lint"],
            )
        } else if is_node {
            trio(
                &["npm", "run", "build"],
                &["npm", "test"],
                &["npm", "run", "lint"],
            )
        } else if is_python {
            vec![
                VerifyStep::new(
                    "syntax check",
                    argv(&["python", "-m", "compileall", "-q", "."]),
                ),
                VerifyStep::new("test", argv(&["python", "-m", "pytest"])),
                VerifyStep::new("lint", argv(&["python", "-m", "ruff", "check", "."])),
            ]
        } else if is_go {
            trio(
                &["go", "build", "./..."],
                &["go", "test", "./..."],
                &["go", "vet", "./..."],
            )
        } else {
            vec![VerifyStep {
                name: "manual verification".to_string(),
                argv: Vec::new(),
                state: GateState::Skipped(format!(
                    "no recognized toolchain in hint '{toolchain_hint}'; \
                     a human must define real build/test checks"
                )),
            }]
        };

        // Kind-specific obligations on top of build/test/lint, where
        // the toolchain has a standard command for them.
        let extra: Option<(&str, Vec<String>)> = match kind {
            AiTaskKind::SecurityAdversary if is_rust => {
                Some(("dependency audit", argv(&["cargo", "audit"])))
            }
            AiTaskKind::SecurityAdversary if is_node => Some((
                "dependency audit",
                argv(&["npm", "audit", "--audit-level=high"]),
            )),
            AiTaskKind::SecurityAdversary if is_python => {
                Some(("dependency audit", argv(&["python", "-m", "pip_audit"])))
            }
            AiTaskKind::SecurityAdversary if is_go => {
                Some(("dependency audit", argv(&["govulncheck", "./..."])))
            }
            AiTaskKind::PerformanceProphecy if is_rust => {
                Some(("benchmark", argv(&["cargo", "bench", "--no-run"])))
            }
            AiTaskKind::PerformanceProphecy if is_node => {
                Some(("benchmark", argv(&["npm", "run", "bench"])))
            }
            AiTaskKind::PerformanceProphecy if is_go => Some((
                "benchmark",
                argv(&["go", "test", "-bench=.", "-run=^$", "./..."]),
            )),
            // Mined property tests only count if they run: name the
            // obligation with the toolchain's own test command.
            AiTaskKind::SpecificationMining => steps
                .iter()
                .find(|step| step.name == "test")
                .map(|step| ("property tests", step.argv.clone())),
            _ => None,
        };
        if let Some((name, extra_argv)) = extra {
            steps.push(VerifyStep::new(name, extra_argv));
        }
        VerificationPlan { steps }
    }

    /// Record a step's outcome. Returns `false` when no step has
    /// that name (a caller bug worth surfacing, not panicking over).
    pub fn mark(&mut self, name: &str, passed: bool, detail: &str) -> bool {
        let state = if passed {
            GateState::Passed
        } else {
            GateState::Failed(detail.to_string())
        };
        self.set_state(name, state)
    }

    /// Mark a step as currently executing.
    pub fn mark_running(&mut self, name: &str) -> bool {
        self.set_state(name, GateState::Running)
    }

    /// Mark a step deliberately not run, with its reason.
    pub fn mark_skipped(&mut self, name: &str, reason: &str) -> bool {
        self.set_state(name, GateState::Skipped(reason.to_string()))
    }

    fn set_state(&mut self, name: &str, state: GateState) -> bool {
        match self.steps.iter_mut().find(|step| step.name == name) {
            Some(step) => {
                step.state = state;
                true
            }
            None => false,
        }
    }

    /// True when the plan is non-empty and every step passed.
    /// (Skipped steps make this false; see `apply_allowed` for the
    /// gate that tolerates honest skips.)
    pub fn all_passed(&self) -> bool {
        !self.steps.is_empty() && self.steps.iter().all(|step| step.state.is_passed())
    }

    /// The apply gate: true only when at least one step passed and
    /// every non-skipped step passed. Pending, running, or failed
    /// steps block; an all-skipped or empty plan blocks. AI proposes,
    /// machinery verifies, the user approves — this is the machinery
    /// saying yes, and it never says yes by default.
    pub fn apply_allowed(&self) -> bool {
        let mut any_passed = false;
        for step in &self.steps {
            match &step.state {
                GateState::Passed => any_passed = true,
                GateState::Skipped(_) => {}
                GateState::Pending | GateState::Running | GateState::Failed(_) => {
                    return false;
                }
            }
        }
        any_passed
    }

    /// Names of failed steps, in plan order.
    pub fn failed_steps(&self) -> Vec<&str> {
        self.steps
            .iter()
            .filter(|step| matches!(step.state, GateState::Failed(_)))
            .map(|step| step.name.as_str())
            .collect()
    }

    /// One line per step: `[state] name — command`, with failure and
    /// skip reasons appended. Plain text, identical in TUI and
    /// desktop.
    pub fn summary(&self) -> String {
        if self.steps.is_empty() {
            return "verification plan is empty; nothing has been verified".to_string();
        }
        self.steps
            .iter()
            .map(|step| {
                let mut line = format!("[{}] {}", step.state.label(), step.name);
                let command = step.command_line();
                if !command.is_empty() {
                    line.push_str(&format!(" — {command}"));
                }
                match &step.state {
                    GateState::Failed(detail) if !detail.trim().is_empty() => {
                        line.push_str(&format!(": {detail}"));
                    }
                    GateState::Skipped(reason) if !reason.trim().is_empty() => {
                        line.push_str(&format!(": {reason}"));
                    }
                    _ => {}
                }
                line
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Deterministic blast-radius estimate for a proposed change: how
/// much of the program a change can break, scored from evidence
/// (files, callers, covering tests, public-API exposure) rather than
/// from how confident its author feels.
///
/// Used to scale review and verification effort, to feed
/// counterfactual-simulation prompts, and to show the user — before
/// approval — whether an AI-proposed change is a pebble or a boulder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlastRadius {
    /// Files the change touches.
    pub files: usize,
    /// Call sites / dependents that consume the changed code.
    pub callers: usize,
    /// Tests covering the changed behavior.
    pub tests: usize,
    /// Risk score, `0..=100`. See [`BlastRadius::estimate`] for the
    /// scoring rule and [`BlastRadius::risk_band`] for its bands.
    pub risk_score: u8,
    /// Human-readable rationale, one note per scoring component, so
    /// the score is auditable rather than oracular.
    pub notes: Vec<String>,
}

impl BlastRadius {
    /// Estimate blast radius from change evidence.
    ///
    /// Scoring (deterministic, monotonic: more files/callers or a
    /// public-API touch never lowers the score; more covering tests
    /// never raises it):
    ///
    /// - files: 4 points each, capped at 36;
    /// - callers: 2 points each, capped at 34;
    /// - public API touched: +20 (downstream consumers outside the
    ///   repo cannot be counted, so they are priced in);
    /// - test cover: +18 with no covering tests, +8 when covering
    ///   tests are fewer than changed files, +0 otherwise;
    /// - total clamped to 100. A change with no files, no callers,
    ///   and no public-API touch scores 0.
    pub fn estimate(
        files_changed: usize,
        callers: usize,
        tests_covering: usize,
        public_api_touched: bool,
    ) -> Self {
        let mut notes = Vec::new();
        if files_changed == 0 && callers == 0 && !public_api_touched {
            notes.push("no files, callers, or public API touched: no change surface".to_string());
            return BlastRadius {
                files: files_changed,
                callers,
                tests: tests_covering,
                risk_score: 0,
                notes,
            };
        }

        let files_points = (files_changed.saturating_mul(4)).min(36);
        notes.push(format!(
            "{files_changed} file(s) changed: +{files_points} risk"
        ));
        let callers_points = (callers.saturating_mul(2)).min(34);
        notes.push(format!(
            "{callers} caller(s) affected: +{callers_points} risk"
        ));

        let api_points = if public_api_touched {
            notes.push(
                "public API touched: +20 risk (external consumers cannot be counted)".to_string(),
            );
            20
        } else {
            notes.push("no public API touched: +0 risk".to_string());
            0
        };

        let cover_points = if tests_covering == 0 {
            notes.push("no covering tests: +18 risk (breakage would be silent)".to_string());
            18
        } else if tests_covering < files_changed {
            notes.push(format!(
                "{tests_covering} covering test(s) for {files_changed} file(s): \
                 +8 risk (thin cover)"
            ));
            8
        } else {
            notes.push(format!(
                "{tests_covering} covering test(s): +0 risk (cover at least matches files)"
            ));
            0
        };

        let total = files_points + callers_points + api_points + cover_points;
        let risk_score = total.min(100) as u8;
        if total > 100 {
            notes.push(format!("raw score {total} clamped to 100"));
        }
        BlastRadius {
            files: files_changed,
            callers,
            tests: tests_covering,
            risk_score,
            notes,
        }
    }

    /// Risk band label: "low" (<25), "moderate" (<50), "high" (<75),
    /// "critical" (≥75).
    pub fn risk_band(&self) -> &'static str {
        match self.risk_score {
            0..=24 => "low",
            25..=49 => "moderate",
            50..=74 => "high",
            _ => "critical",
        }
    }

    /// One-line summary for panels and approval prompts, e.g.
    /// "blast radius 62/100 (high): 5 file(s), 12 caller(s), 3
    /// covering test(s)".
    pub fn summary(&self) -> String {
        format!(
            "blast radius {}/100 ({}): {} file(s), {} caller(s), {} covering test(s)",
            self.risk_score,
            self.risk_band(),
            self.files,
            self.callers,
            self.tests
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn every_kind_has_title_instruction_and_sections() {
        for kind in AiTaskKind::ALL {
            assert!(!kind.title().is_empty());
            assert!(!kind.slug().is_empty());
            assert!(kind.instruction().len() > 200, "{}", kind.title());
            assert!(kind.required_output_sections().len() >= 4);
        }
    }

    #[test]
    fn add_section_truncates_to_budget_with_marker() {
        let mut pack = ContextPack::new("t", AiTaskKind::SemanticDiffReview, 60);
        assert!(pack.add_section("Diff", "x".repeat(500), "git"));
        assert!(pack.total_chars() <= 60);
        assert!(pack.sections[0].body.ends_with(TRUNCATION_MARKER));
        // Budget spent: a further section is refused, not stubbed.
        assert!(!pack.add_section("More", "body", "git"));
        assert_eq!(pack.section_labels(), vec!["Diff"]);
    }

    #[test]
    fn add_section_keeps_whole_body_that_fits() {
        let mut pack = ContextPack::with_default_budget("t", AiTaskKind::IntentArchaeology);
        assert!(pack.add_section("Definition", "fn main() {}", "index"));
        assert_eq!(pack.sections[0].body, "fn main() {}");
        assert_eq!(
            pack.remaining_budget(),
            DEFAULT_BUDGET_CHARS - pack.total_chars()
        );
    }

    #[test]
    fn truncation_respects_char_boundaries() {
        let mut pack = ContextPack::new("t", AiTaskKind::SemanticDiffReview, 50);
        assert!(pack.add_section("S", "é".repeat(200), "src"));
        assert!(pack.total_chars() <= 50);
        assert!(pack.render().contains(TRUNCATION_MARKER.trim()));
    }

    #[test]
    fn symbol_context_pack_orders_and_omits_empty_classes() {
        let pack = ContextPack::from_symbol_context(
            "retry_backoff",
            "src/net.rs",
            42,
            "fn retry_backoff() {}",
            &strings(&["src/client.rs:10"]),
            &strings(&["tests/retry.rs::backoff_caps"]),
            &[],
            &strings(&["warning: unused variable"]),
        );
        assert_eq!(
            pack.section_labels(),
            vec!["Symbol", "Definition", "References", "Tests", "Diagnostics"]
        );
        let rendered = pack.render();
        assert!(rendered.contains("retry_backoff — src/net.rs:42"));
        assert!(!rendered.contains("Source: git history"));
        assert!(rendered.contains("- src/client.rs:10"));
    }

    #[test]
    fn diff_context_pack_handles_empty_diff_and_branch() {
        let pack = ContextPack::from_diff_context("", "", &strings(&["abc123 fix retry"]));
        assert_eq!(pack.task_kind, AiTaskKind::SemanticDiffReview);
        assert!(pack.render().contains("(empty diff)"));
        assert!(pack.render().contains("unknown branch"));
        assert!(pack.render().contains("- abc123 fix retry"));
    }

    #[test]
    fn compose_prompt_carries_instruction_context_and_contract() {
        let pack = ContextPack::from_diff_context("+let x = 1;", "main", &[]);
        let prompt = compose_prompt(AiTaskKind::AdversarialReview, &pack);
        assert!(prompt.contains(AiTaskKind::AdversarialReview.instruction()));
        assert!(prompt.contains("+let x = 1;"));
        for section in AiTaskKind::AdversarialReview.required_output_sections() {
            assert!(prompt.contains(&format!("## {section}")), "{section}");
        }
        assert!(prompt.contains("VERDICT:"));
        assert!(prompt.contains("CONFIDENCE:"));
    }

    #[test]
    fn parse_output_reads_contract_form() {
        let text = "## Intent\nFix retry.\n\n## Risk\nLow.\n\n## Correctness\n\
                    Sound.\n\n## Test Impact\nOne new test.\n\n## Recommendations\n\
                    Ship it.\n\nVERDICT: Safe to merge\nCONFIDENCE: 87\n";
        let parsed = parse_output(AiTaskKind::SemanticDiffReview, text);
        assert!(parsed.is_complete());
        assert_eq!(parsed.verdict.as_deref(), Some("Safe to merge"));
        assert_eq!(parsed.confidence, Some(87));
        assert_eq!(parsed.section("Intent"), Some("Fix retry."));
    }

    #[test]
    fn parse_output_tolerates_heading_decoration_and_case() {
        let text = "preamble the model should not have written\n\
                    **purpose**\nIt retries.\n\
                    2. evidence:\nCommit abc.\n\
                    ### DEPENDENTS\nclient.rs\n\
                    ## Removal Impact\nRetries stop.\n\
                    ## Uncertainties\nOriginal ticket lost.\n\
                    verdict: load-bearing\nconfidence: 64%\n";
        let parsed = parse_output(AiTaskKind::IntentArchaeology, text);
        assert!(parsed.is_complete(), "{parsed:?}");
        assert_eq!(parsed.confidence, Some(64));
        assert_eq!(parsed.section("Purpose"), Some("It retries."));
    }

    #[test]
    fn parse_output_reports_missing_and_empty_sections() {
        let text = "## Root Cause\n\n## Evidence\nLog line 9.\nVERDICT: unclear\n";
        let parsed = parse_output(AiTaskKind::SelfHealingBuild, text);
        assert!(!parsed.has_all_sections());
        assert!(parsed.missing_sections.contains(&"Root Cause".to_string()));
        assert!(parsed.missing_sections.contains(&"Minimal Fix".to_string()));
        assert!(!parsed.missing_sections.contains(&"Evidence".to_string()));
        assert_eq!(parsed.confidence, None);
    }

    #[test]
    fn parse_output_clamps_confidence() {
        let high = parse_output(AiTaskKind::SemanticDiffReview, "CONFIDENCE: 150\n");
        assert_eq!(high.confidence, Some(100));
        let low = parse_output(AiTaskKind::SemanticDiffReview, "CONFIDENCE: -5\n");
        assert_eq!(low.confidence, Some(0));
        let none = parse_output(AiTaskKind::SemanticDiffReview, "CONFIDENCE: high\n");
        assert_eq!(none.confidence, None);
    }

    #[test]
    fn parse_output_merges_repeated_headings_and_keeps_unknown_ones() {
        let text = "## Findings\nFirst.\n## Notes to self\nscratch\n\
                    ## Findings\nSecond.\n";
        let parsed = parse_output(AiTaskKind::AdversarialReview, text);
        let findings = parsed.section("Findings").unwrap_or("");
        assert!(findings.contains("First."));
        assert!(findings.contains("Notes to self"));
        assert!(findings.contains("Second."));
        assert_eq!(parsed.sections.len(), 1);
    }

    #[test]
    fn verification_plan_toolchains() {
        let cargo = VerificationPlan::new_for(AiTaskKind::SemanticDiffReview, "Cargo (Rust)");
        assert_eq!(cargo.steps[0].argv[0], "cargo");
        let npm = VerificationPlan::new_for(AiTaskKind::SemanticDiffReview, "node/npm");
        assert_eq!(npm.steps[1].command_line(), "npm test");
        let pytest = VerificationPlan::new_for(AiTaskKind::SemanticDiffReview, "python");
        assert!(
            pytest
                .steps
                .iter()
                .any(|step| step.argv.contains(&"pytest".to_string()))
        );
        let go = VerificationPlan::new_for(AiTaskKind::SemanticDiffReview, "go");
        assert_eq!(go.steps[0].command_line(), "go build ./...");
    }

    #[test]
    fn verification_plan_kind_specific_steps() {
        let security = VerificationPlan::new_for(AiTaskKind::SecurityAdversary, "cargo");
        assert!(
            security
                .steps
                .iter()
                .any(|step| step.name == "dependency audit")
        );
        let perf = VerificationPlan::new_for(AiTaskKind::PerformanceProphecy, "go");
        assert!(perf.steps.iter().any(|step| step.name == "benchmark"));
        let spec = VerificationPlan::new_for(AiTaskKind::SpecificationMining, "npm");
        assert!(spec.steps.iter().any(|step| step.name == "property tests"));
    }

    #[test]
    fn apply_gate_never_opens_by_default() {
        let mut plan = VerificationPlan::new_for(AiTaskKind::SemanticDiffReview, "cargo");
        assert!(!plan.apply_allowed());
        assert!(!plan.all_passed());
        assert!(plan.mark("build", true, ""));
        assert!(!plan.apply_allowed(), "test and lint still pending");
        assert!(plan.mark("test", true, ""));
        assert!(plan.mark_skipped("lint", "no clippy in this environment"));
        assert!(plan.apply_allowed(), "passed + honest skip opens the gate");
        assert!(!plan.all_passed(), "a skip is not a pass");
    }

    #[test]
    fn apply_gate_blocks_on_failure_and_all_skipped() {
        let mut plan = VerificationPlan::new_for(AiTaskKind::SemanticDiffReview, "npm");
        plan.mark("build", true, "");
        plan.mark("test", false, "2 failing");
        plan.mark("lint", true, "");
        assert!(!plan.apply_allowed());
        assert_eq!(plan.failed_steps(), vec!["test"]);
        assert!(plan.summary().contains("[failed] test"));

        let generic = VerificationPlan::new_for(AiTaskKind::SemanticDiffReview, "cobol");
        assert!(
            !generic.apply_allowed(),
            "all-skipped must not open the gate"
        );
        assert!(generic.summary().contains("manual verification"));
        assert!(!VerificationPlan::new(Vec::new()).apply_allowed());
    }

    #[test]
    fn mark_unknown_step_returns_false() {
        let mut plan = VerificationPlan::new_for(AiTaskKind::SemanticDiffReview, "cargo");
        assert!(!plan.mark("deploy", true, ""));
        assert!(!plan.mark_running("deploy"));
        assert!(plan.mark_running("build"));
        assert!(!plan.apply_allowed());
    }

    #[test]
    fn blast_radius_scores_and_explains() {
        let none = BlastRadius::estimate(0, 0, 0, false);
        assert_eq!(none.risk_score, 0);
        assert_eq!(none.risk_band(), "low");

        let small = BlastRadius::estimate(1, 2, 3, false);
        assert_eq!(small.risk_score, 4 + 4);
        assert_eq!(small.notes.len(), 4);

        let huge = BlastRadius::estimate(50, 200, 0, true);
        assert_eq!(huge.risk_score, 100);
        assert_eq!(huge.risk_band(), "critical");
        assert!(huge.summary().contains("100/100"));
    }

    #[test]
    fn blast_radius_is_monotonic() {
        let base = BlastRadius::estimate(3, 5, 3, false).risk_score;
        assert!(BlastRadius::estimate(4, 5, 3, false).risk_score >= base);
        assert!(BlastRadius::estimate(3, 6, 3, false).risk_score >= base);
        assert!(BlastRadius::estimate(3, 5, 3, true).risk_score > base);
        assert!(BlastRadius::estimate(3, 5, 0, false).risk_score > base);
        assert!(BlastRadius::estimate(3, 5, 30, false).risk_score <= base);
    }
}
