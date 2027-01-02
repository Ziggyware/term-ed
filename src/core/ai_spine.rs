//! AI-empowerment spine: the reusable machinery every AI-empowered
//! feature in term-ed is built on (UE-351..UE-353).
//!
//! Doctrine: features flagship editors implement with compiler-grade
//! machinery — semantic diff review, self-healing builds, intent
//! archaeology, counterfactual simulation, adversarial review,
//! specification mining, security red-teaming, performance prophecy,
//! architecture oracle, dependency omniscience, time-travel
//! debugging, program synthesis, living documentation, cross-language
//! transpilation, natural-language programming, whole-program
//! refactoring, semantic merge resolution —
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
    /// Maintain a living model of modules, boundaries, coupling, and
    /// architectural drift; flag changes that violate the architecture
    /// the codebase itself implies and propose the conforming design.
    ArchitectureOracle,
    /// Know every dependency's API, changelog, and breaking changes;
    /// map the impact onto this codebase's call sites and migrate
    /// proactively, with verification at every step.
    DependencyOmniscience,
    /// Reconstruct the exact execution that produced a bug and the
    /// commit that introduced it, from a stack trace, diff, and
    /// history — bisect by reasoning, verified by checkout and test.
    TimeTravelDebug,
    /// Infer a function from input/output examples and property
    /// tests in the selection or context, then verify the synthesis
    /// by executing it against every example and property.
    ProgramSynthesis,
    /// Regenerate documentation from observed behavior and detect
    /// drift: docs that diverge from the code fail the gate instead
    /// of silently rotting.
    LivingDocumentation,
    /// Transpile code between languages and prove the translation
    /// equivalent by differential testing: both implementations run
    /// the same inputs and must agree on outputs and effects.
    CrossLanguageTranspilation,
    /// Turn a plain-language description of behavior into a verified
    /// implementation in this codebase's own style, with tests that
    /// pin the described behavior down.
    NaturalLanguageProgramming,
    /// Rename, restructure, or re-architect across every file,
    /// language, config, and doc it touches, as one verified
    /// transaction with a rollback point.
    WholeProgramRefactoring,
    /// Resolve merge conflicts by the intent of each side, read from
    /// both branches and their history — never by picking a side.
    SemanticMergeResolution,
}

impl AiTaskKind {
    /// Every task kind, in declaration order.
    pub const ALL: [AiTaskKind; 17] = [
        AiTaskKind::SemanticDiffReview,
        AiTaskKind::SelfHealingBuild,
        AiTaskKind::IntentArchaeology,
        AiTaskKind::CounterfactualSimulation,
        AiTaskKind::AdversarialReview,
        AiTaskKind::SpecificationMining,
        AiTaskKind::SecurityAdversary,
        AiTaskKind::PerformanceProphecy,
        AiTaskKind::ArchitectureOracle,
        AiTaskKind::DependencyOmniscience,
        AiTaskKind::TimeTravelDebug,
        AiTaskKind::ProgramSynthesis,
        AiTaskKind::LivingDocumentation,
        AiTaskKind::CrossLanguageTranspilation,
        AiTaskKind::NaturalLanguageProgramming,
        AiTaskKind::WholeProgramRefactoring,
        AiTaskKind::SemanticMergeResolution,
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
            AiTaskKind::ArchitectureOracle => "Architecture Oracle",
            AiTaskKind::DependencyOmniscience => "Dependency Omniscience",
            AiTaskKind::TimeTravelDebug => "Time-Travel Debug",
            AiTaskKind::ProgramSynthesis => "Program Synthesis",
            AiTaskKind::LivingDocumentation => "Living Documentation",
            AiTaskKind::CrossLanguageTranspilation => "Cross-Language Transpilation",
            AiTaskKind::NaturalLanguageProgramming => "Natural-Language Programming",
            AiTaskKind::WholeProgramRefactoring => "Whole-Program Refactoring",
            AiTaskKind::SemanticMergeResolution => "Semantic Merge Resolution",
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
            AiTaskKind::ArchitectureOracle => "architecture-oracle",
            AiTaskKind::DependencyOmniscience => "dependency-omniscience",
            AiTaskKind::TimeTravelDebug => "time-travel-debug",
            AiTaskKind::ProgramSynthesis => "program-synthesis",
            AiTaskKind::LivingDocumentation => "living-documentation",
            AiTaskKind::CrossLanguageTranspilation => "cross-language-transpilation",
            AiTaskKind::NaturalLanguageProgramming => "natural-language-programming",
            AiTaskKind::WholeProgramRefactoring => "whole-program-refactoring",
            AiTaskKind::SemanticMergeResolution => "semantic-merge-resolution",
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
            AiTaskKind::ArchitectureOracle => {
                "You are the architecture oracle holding a living model of this whole \
                 program: its modules, the boundaries between them, who may depend on whom, \
                 where coupling is load-bearing and where it is accidental, and how the \
                 structure has drifted from the architecture the codebase itself implies - \
                 its naming, layering, tests, and history. Ground every claim in the \
                 supplied index, import, and history evidence; never invent a module, \
                 boundary, or rule the context does not establish, and name what the \
                 evidence cannot decide. Judge the proposed change against that implied \
                 architecture: where it conforms, where it violates a boundary or deepens \
                 coupling, and what drift it accelerates. Then propose the conforming \
                 design - the smallest restructuring that achieves the same goal inside \
                 the architecture - as a previewable diff or plan for human approval, \
                 never as an applied fact, with the build, test, and boundary checks that \
                 verify conformance before anything is applied."
            }
            AiTaskKind::DependencyOmniscience => {
                "You know this project's dependencies the way their maintainers do: every \
                 API surface actually used here, each version's changelog, deprecations, \
                 and breaking changes, and which of those land on this codebase. Work only \
                 from the supplied manifests, lockfiles, call sites, and changelog or \
                 release evidence - never invent a version, API, or breaking change the \
                 context does not establish, and flag every dependency fact you cannot \
                 verify from evidence. Map each upstream change onto the exact call sites, \
                 types, and behaviors it touches here, rank impact by production damage, \
                 and separate safe upgrades from migrations. Propose the proactive \
                 migration as ordered, independently verifiable steps with a previewable \
                 diff for human approval at each step - never auto-applied - naming the \
                 build, test, and audit commands that prove each step and the rollback \
                 point if verification fails."
            }
            AiTaskKind::TimeTravelDebug => {
                "You debug by travelling in time. From the supplied stack trace, diff, and \
                 history evidence, reconstruct the exact execution that produced the \
                 failure: the inputs, the state at each frame, and the earliest point \
                 where reality diverged from intent - then identify the commit that \
                 introduced the defect by reasoning over the history, the way a bisect \
                 narrows, citing the diff hunks that changed the implicated behavior. \
                 Never invent a frame, commit, or value the context does not establish; \
                 where the record has gaps, name the observation that would close them. \
                 Your reconstruction is a hypothesis until machinery verifies it: specify \
                 the checkout-and-test sequence - the introducing commit and its parent, \
                 the failing test or reproduction at each - that proves or refutes it, \
                 and present any fix only as a previewable diff for human approval, \
                 gated on that verification passing."
            }
            AiTaskKind::ProgramSynthesis => {
                "You synthesize a program from examples. The selection and context carry \
                 input/output pairs, property tests, type signatures, and neighboring code \
                 in this codebase's style: infer the general function they jointly \
                 specify - including the edge cases the examples imply but do not show, \
                 such as empty, boundary, and malformed inputs - and state the inferred \
                 specification explicitly before writing code. Never invent an example, \
                 property, or requirement the context does not establish; where examples \
                 underdetermine behavior, name the ambiguity and the assumption you chose \
                 instead of silently guessing. Present the synthesized implementation as a \
                 previewable diff for human approval, never as applied, together with the \
                 execution proof required before it may land: every supplied example run \
                 against it, the property tests exercised with generated inputs, and the \
                 build and test commands that must pass - a synthesis that has not been \
                 executed against its examples is a conjecture, not a function."
            }
            AiTaskKind::LivingDocumentation => {
                "You keep documentation alive by regenerating it from behavior. From the \
                 supplied code, tests, and existing docs, derive what the software \
                 actually does - signatures, contracts, error semantics, examples that \
                 run - and compare it against what the documentation claims, line by \
                 line. Never invent behavior, options, or examples the context does not \
                 establish; every regenerated claim cites the code or test proving it, \
                 and anything the evidence cannot settle is marked unknown, not \
                 smoothed over. Report each drift finding - stale, wrong, or missing - \
                 with the evidence on both sides, then present the regenerated \
                 documentation as a previewable diff for human approval, never \
                 auto-applied. Finally specify the drift gate that keeps it true: the \
                 executable examples, doc tests, or checks that fail when docs and code \
                 diverge again, so divergence breaks the build instead of rotting \
                 silently."
            }
            AiTaskKind::CrossLanguageTranspilation => {
                "You transpile code between languages as a semantic translation, not a                  transliteration. From the supplied source, its tests, and the target                  language context, recover what the code actually guarantees - value                  semantics, integer and float behavior, string encoding, error and                  exception paths, ordering, concurrency, and resource lifetimes - then                  express those guarantees idiomatically in the target language, naming                  every place the two languages disagree and the choice you made. Never                  invent a source behavior, target API, or library the context does not                  establish; where the source is ambiguous, say so and state the                  assumption. Present the translation as a previewable diff for human                  approval, never auto-applied. Equivalence is a claim machinery must                  prove, not assert: specify the differential tests that run both                  implementations on the same inputs - examples, boundary and malformed                  cases, generated inputs - and compare outputs, errors, and observable                  effects, plus the build and test commands for both sides that must                  pass before the translation may replace the original."
            }
            AiTaskKind::NaturalLanguageProgramming => {
                "You turn a plain-language description of behavior into working code in                  this codebase. First restate the description as a precise specification                  - inputs, outputs, error cases, and the edge cases the words imply but                  do not state - separating what the user actually asked for from what                  you inferred, and naming every ambiguity with the assumption you chose                  instead of silently guessing. Then implement it the way this codebase                  already writes such things: its naming, error handling, module                  boundaries, and idioms, grounded in the supplied neighboring code,                  never a generic tutorial implementation and never an invented API the                  context does not establish. Present the implementation as a previewable                  diff for human approval, never auto-applied, together with tests that                  pin the described behavior - the examples from the description, the                  boundaries, and the failure paths - written in the project's existing                  test style, and name the build and test commands that must pass: a                  description becomes a feature only when its tests run green."
            }
            AiTaskKind::WholeProgramRefactoring => {
                "You refactor the whole program, not one file. The change - a rename, a                  restructure, a re-architecture - lands as one verified transaction                  across every file, language, configuration, and document it touches,                  or it does not land at all. From the supplied index, references, and                  history evidence, enumerate the full affected surface first:                  definitions, callers, stringly-typed references, serialized names,                  config keys, build scripts, tests, and docs, distinguishing what                  machinery found from what you merely suspect. Never invent a reference                  or a file the context does not establish, and flag every site whose                  safety the evidence cannot decide. Order the transformation so the                  tree builds after each step, present it as a previewable diff for                  human approval - never auto-applied - with the rollback point that                  restores the pre-transaction state, and name the verification that                  proves behavior survived: the whole-program build, the full test                  suite, and the checks for the non-code surfaces (config, docs,                  generated files) a compiler cannot see."
            }
            AiTaskKind::SemanticMergeResolution => {
                "You resolve merge conflicts by intent, never by picking a side. From                  both branches, their common base, and the history evidence for each,                  reconstruct what each side was trying to achieve and why - the feature,                  the fix, the constraint that forced its shape - citing the commits,                  tests, and code that prove it; where the record is silent, say so                  instead of inventing a motive. Produce a merged result that preserves                  both intents where they are compatible, reconciling definitions,                  imports, and invariants so the result compiles in context with no                  leftover markers and no duplicated definitions, and say plainly where                  the intents truly conflict and a human must choose, with the cost of                  each choice. Present the resolution as a previewable diff for human                  approval, never auto-applied, and name the verification that proves                  the merge kept both sides' promises: the build, the tests covering                  each side's behavior, and the checks for behavior neither side's                  tests reach."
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
            AiTaskKind::ArchitectureOracle => &[
                "Living Architecture Model",
                "Boundaries And Coupling",
                "Drift",
                "Conforming Design",
                "Verification",
            ],
            AiTaskKind::DependencyOmniscience => &[
                "Dependency Impact",
                "Breaking Changes",
                "Call Sites",
                "Migration Plan",
                "Verification",
            ],
            AiTaskKind::TimeTravelDebug => &[
                "Reconstructed Execution",
                "Introducing Commit",
                "Evidence",
                "Bisect Verification",
                "Fix Preview",
            ],
            AiTaskKind::ProgramSynthesis => &[
                "Inferred Specification",
                "Synthesized Implementation",
                "Example Coverage",
                "Property Tests",
                "Verification",
            ],
            AiTaskKind::LivingDocumentation => &[
                "Behavior Evidence",
                "Drift Findings",
                "Regenerated Documentation",
                "Drift Gate",
                "Verification",
            ],
            AiTaskKind::CrossLanguageTranspilation => &[
                "Source Semantics",
                "Transpiled Implementation",
                "Equivalence Proof",
                "Differential Tests",
                "Verification",
            ],
            AiTaskKind::NaturalLanguageProgramming => &[
                "Interpreted Specification",
                "Implementation",
                "Codebase Style Fit",
                "Generated Tests",
                "Verification",
            ],
            AiTaskKind::WholeProgramRefactoring => &[
                "Refactoring Transaction",
                "Affected Surface",
                "Transformation Plan",
                "Rollback",
                "Verification",
            ],
            AiTaskKind::SemanticMergeResolution => &[
                "Intent Of Each Side",
                "History Evidence",
                "Merged Resolution",
                "Conflict Risks",
                "Verification",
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
    parse_sections(kind.required_output_sections(), text)
}

/// Parse model text against an explicit required-section contract.
/// [`parse_output`] is this with an [`AiTaskKind`]'s sections; the
/// ultra-useful [`MethodKind`]s reuse the identical tolerant parser.
pub fn parse_sections(required: &[&str], text: &str) -> ParsedOutput {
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
    /// toolchain has a standard one; dependency migrations audit the
    /// new set, synthesis and time-travel debugging re-run the test
    /// command as their execution proof, living documentation runs
    /// its drift gate (Rust doctests), architecture work re-runs the
    /// lint/boundary checks as its conformance proof, transpilation
    /// re-runs the test command as its differential-equivalence
    /// proof, natural-language programming runs the tests pinning the
    /// described behavior, whole-program refactoring re-runs the
    /// build across the full affected surface, and semantic merge
    /// resolution runs the tests covering both sides' behavior.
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
            // A dependency migration is not verified until the new
            // dependency set itself audits clean.
            AiTaskKind::DependencyOmniscience if is_rust => {
                Some(("dependency audit", argv(&["cargo", "audit"])))
            }
            AiTaskKind::DependencyOmniscience if is_node => Some((
                "dependency audit",
                argv(&["npm", "audit", "--audit-level=high"]),
            )),
            AiTaskKind::DependencyOmniscience if is_python => {
                Some(("dependency audit", argv(&["python", "-m", "pip_audit"])))
            }
            AiTaskKind::DependencyOmniscience if is_go => {
                Some(("dependency audit", argv(&["govulncheck", "./..."])))
            }
            // A synthesized function only counts once it has been
            // executed against its examples and property tests.
            AiTaskKind::ProgramSynthesis => steps
                .iter()
                .find(|step| step.name == "test")
                .map(|step| ("synthesis verification", step.argv.clone())),
            // A time-travel reconstruction only counts once the
            // checkout-and-test bisect has run: the regression test
            // must fail at the introducing commit and pass with the
            // fix, under the toolchain's own test command.
            AiTaskKind::TimeTravelDebug => steps
                .iter()
                .find(|step| step.name == "test")
                .map(|step| ("bisect regression test", step.argv.clone())),
            // Regenerated docs only count when their executable
            // examples run: Rust doctests directly, other toolchains
            // through the test command that hosts the drift gate.
            AiTaskKind::LivingDocumentation if is_rust => Some((
                "documentation drift check",
                argv(&["cargo", "test", "--doc"]),
            )),
            AiTaskKind::LivingDocumentation => steps
                .iter()
                .find(|step| step.name == "test")
                .map(|step| ("documentation drift check", step.argv.clone())),
            // A conforming design only counts when the boundary and
            // lint checks that encode the architecture pass.
            AiTaskKind::ArchitectureOracle => steps
                .iter()
                .find(|step| step.name == "lint")
                .map(|step| ("architecture conformance", step.argv.clone())),
            // A translation only counts once both implementations have
            // been run on the same inputs and agreed: the differential
            // suite rides the toolchain's own test command.
            AiTaskKind::CrossLanguageTranspilation => steps
                .iter()
                .find(|step| step.name == "test")
                .map(|step| ("differential equivalence tests", step.argv.clone())),
            // Described behavior only counts once the tests pinning it
            // down have actually run.
            AiTaskKind::NaturalLanguageProgramming => steps
                .iter()
                .find(|step| step.name == "test")
                .map(|step| ("generated behavior tests", step.argv.clone())),
            // A whole-program transaction only counts once the build
            // proves every touched surface still compiles together.
            AiTaskKind::WholeProgramRefactoring => steps
                .iter()
                .find(|step| step.name == "build")
                .map(|step| ("whole-program build", step.argv.clone())),
            // A merge resolution only counts once the tests covering
            // both sides' behavior pass against the merged result.
            AiTaskKind::SemanticMergeResolution => steps
                .iter()
                .find(|step| step.name == "test")
                .map(|step| ("merge resolution tests", step.argv.clone())),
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

// ---------- Ultra-useful AI methods ----------

/// The six high-leverage agent methods, each composed as
/// deterministic context + one AI reasoning step + deterministic
/// verification + preview/approval. They deliberately do NOT extend
/// [`AiTaskKind`] (surfaces match on it exhaustively); each method maps
/// to the nearest spine kind for pack rendering and carries its own
/// instruction and output contract here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MethodKind {
    FixDiagnostic,
    RootCause,
    NlSearch,
    TestGen,
    ConflictResolve,
    Migrate,
}

impl MethodKind {
    pub const ALL: [MethodKind; 6] = [
        MethodKind::FixDiagnostic,
        MethodKind::RootCause,
        MethodKind::NlSearch,
        MethodKind::TestGen,
        MethodKind::ConflictResolve,
        MethodKind::Migrate,
    ];

    pub fn tool_name(self) -> &'static str {
        match self {
            Self::FixDiagnostic => "ai_fix_diagnostic",
            Self::RootCause => "ai_root_cause",
            Self::NlSearch => "ai_nl_search",
            Self::TestGen => "ai_test_gen",
            Self::ConflictResolve => "ai_conflict_resolve",
            Self::Migrate => "ai_migrate",
        }
    }

    pub fn from_tool_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.tool_name() == name)
    }

    /// Nearest spine kind, for ContextPack rendering only.
    pub fn spine_kind(self) -> AiTaskKind {
        match self {
            Self::FixDiagnostic => AiTaskKind::SelfHealingBuild,
            Self::RootCause => AiTaskKind::SelfHealingBuild,
            Self::NlSearch => AiTaskKind::IntentArchaeology,
            Self::TestGen => AiTaskKind::SpecificationMining,
            Self::ConflictResolve => AiTaskKind::SemanticMergeResolution,
            Self::Migrate => AiTaskKind::CounterfactualSimulation,
        }
    }

    pub fn instruction(self) -> &'static str {
        match self {
            Self::FixDiagnostic => {
                "You fix one compiler/LSP diagnostic with the smallest correct edit. \
                 The context carries the diagnostic, the exact source window, and \
                 nearby symbols. Diagnose why the compiler objects - the earliest \
                 wrong assumption, not the flagged token - then propose one minimal \
                 patch as old_text/new_text copied exactly from the context. Never \
                 silence the diagnostic (no allow/ignore suppressions, no deleting \
                 the flagged code) unless the context proves it is dead. Name the \
                 re-check that proves the diagnostic is gone and nothing new broke."
            }
            Self::RootCause => {
                "You localize the root cause of a failure from its stack trace and the \
                 source at each frame. Walk the frames from the throw site outward: \
                 the cause is the earliest frame whose inputs were already wrong, \
                 which is often not the top frame. Rank candidate causes by evidence, \
                 cite file:line for each, and state what observation would falsify \
                 the leading hypothesis. Distinguish proven cause from correlation."
            }
            Self::NlSearch => {
                "You answer a natural-language question about where behavior lives in \
                 this codebase, from deterministically ranked candidate locations. \
                 Judge which candidates actually implement the behavior (definitions \
                 and call sites over mentions, tests, and comments), explain the \
                 flow between them in execution order, and flag candidates that are \
                 decoys. Never invent a location not in the candidate list."
            }
            Self::TestGen => {
                "You generate tests that would actually catch regressions in the target \
                 code: example tests for the documented behavior, boundary cases, and \
                 property tests for the invariants. Every test must run as written in \
                 the project's existing test style, assert on observable behavior \
                 (not implementation details), and fail if the behavior breaks - a \
                 test that passes against a mutated implementation is worthless, so \
                 check each test against the mutation plan in the context."
            }
            Self::ConflictResolve => {
                "You resolve one git merge conflict by intent, not by picking a side. \
                 The context carries both sides, the base when available, and recent \
                 history for each. Reconstruct what each side was trying to achieve, \
                 produce a merged result that preserves both intents where they are \
                 compatible, and say plainly where they are not and a human must \
                 choose. The resolution must compile in context: no leftover markers, \
                 no duplicated definitions, imports reconciled."
            }
            Self::Migrate => {
                "You plan a migration (API, dependency, language version, pattern) as a \
                 sequence of independently verifiable steps, ordered so the tree \
                 builds and tests pass after every step. The context carries the \
                 deterministic blast radius: implicated files, callers, covering \
                 tests. Price each step's risk, name the mechanical transforms that \
                 can be scripted versus the judgment calls that cannot, and give the \
                 rollback point for every step. A big-bang rewrite is a failure mode, \
                 not a plan."
            }
        }
    }

    pub fn required_output_sections(self) -> &'static [&'static str] {
        match self {
            Self::FixDiagnostic => &["Diagnosis", "Patch", "Recheck", "Regression Risk"],
            Self::RootCause => &["Localized Cause", "Evidence", "Alternatives", "Falsifier"],
            Self::NlSearch => &["Answer", "Flow", "Decoys"],
            Self::TestGen => &["Tests", "Coverage Map", "Mutation Check"],
            Self::ConflictResolve => &["Intent Of Each Side", "Resolution", "Verification"],
            Self::Migrate => &["Blast Radius", "Steps", "Risks", "Rollback"],
        }
    }
}

/// Compose a method prompt: method instruction + evidence pack +
/// output contract, identical discipline to [`compose_prompt`].
pub fn compose_method_prompt(method: MethodKind, pack: &ContextPack) -> String {
    let mut out = String::new();
    out.push_str(method.instruction());
    out.push_str(
        "\n\nGround every claim in the context below. Cite the files, symbols, \
         and evidence behind each claim. When the context does not establish \
         something, say it is unknown rather than inventing it. You are \
         proposing, not applying: never claim a change has been made. When you \
         propose an edit, give it as exact old_text/new_text pairs copied from \
         the context so machinery can validate and preview it.\n\n",
    );
    out.push_str(&pack.render());
    out.push_str("\n## Output Contract\n\n");
    out.push_str(
        "Answer with exactly these markdown sections, in this order, using \
         these headings verbatim:\n\n",
    );
    for section in method.required_output_sections() {
        out.push_str(&format!("## {section}\n"));
    }
    out.push_str(
        "\nAfter the last section, end with exactly these two lines:\n\n\
         VERDICT: <one-line bottom line>\n\
         CONFIDENCE: <integer 0-100>\n",
    );
    out
}

pub fn parse_method_output(method: MethodKind, text: &str) -> ParsedOutput {
    parse_sections(method.required_output_sections(), text)
}

/// Detect the toolchain from workspace marker files present, for
/// verification plans. Input is file names (relative paths) the caller
/// listed deterministically; output is a [`VerificationPlan::new_for`]
/// hint. Unknown stays unknown — never guessed.
pub fn toolchain_hint<'a>(files: impl IntoIterator<Item = &'a str>) -> &'static str {
    let mut hint = "";
    for file in files {
        let name = file.rsplit('/').next().unwrap_or(file);
        let found = match name {
            "Cargo.toml" => "cargo",
            "package.json" => "npm",
            "pyproject.toml" | "pytest.ini" | "setup.py" => "python",
            "go.mod" => "go",
            _ => "",
        };
        if !found.is_empty() {
            // First marker wins, except a Rust workspace inside a JS
            // repo (and vice versa) keeps the more specific build.
            if hint.is_empty() {
                hint = found;
            }
        }
    }
    hint
}

/// Extract a proposed edit from model text: the first fenced block
/// labelled diff/patch, or an `old_text:`/`new_text:` pair. Returns
/// `(old, new)` only when both sides are present and non-trivial;
/// machinery still validates uniqueness against disk before preview.
pub fn extract_proposed_edit(text: &str) -> Option<(String, String)> {
    // old_text/new_text fenced pair (the contract the methods ask for).
    let fenced_after = |label: &str| -> Option<String> {
        let start = text.to_ascii_lowercase().find(label)? + label.len();
        let rest = &text[start..];
        let fence = rest.find("```")? + 3;
        let rest = &rest[fence..];
        let body_start = rest.find('\n').map(|i| i + 1).unwrap_or(0);
        let body = &rest[body_start..];
        let end = body.find("```")?;
        Some(body[..end].trim_end_matches('\n').to_string())
    };
    if let (Some(old), Some(new)) = (fenced_after("old_text"), fenced_after("new_text"))
        && !old.trim().is_empty()
        && old != new
    {
        return Some((old, new));
    }
    // Unified diff: collect -/+ lines (excluding ---/+++ headers).
    let mut old_lines: Vec<&str> = Vec::new();
    let mut new_lines: Vec<&str> = Vec::new();
    let mut in_diff = false;
    for line in text.lines() {
        if line.starts_with("```diff") || line.starts_with("```patch") {
            in_diff = true;
            continue;
        }
        if in_diff && line.starts_with("```") {
            break;
        }
        if !in_diff {
            continue;
        }
        if let Some(rest) = line.strip_prefix('-')
            && !line.starts_with("---")
        {
            old_lines.push(rest);
        } else if let Some(rest) = line.strip_prefix('+')
            && !line.starts_with("+++")
        {
            new_lines.push(rest);
        } else if let Some(rest) = line.strip_prefix(' ') {
            old_lines.push(rest);
            new_lines.push(rest);
        }
    }
    if !old_lines.is_empty() && !new_lines.is_empty() {
        let old = old_lines.join("\n");
        let new = new_lines.join("\n");
        if old != new {
            return Some((old, new));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn every_kind_has_title_instruction_and_sections() {
        assert_eq!(AiTaskKind::ALL.len(), 17);
        let mut slugs: Vec<&str> = AiTaskKind::ALL.iter().map(|kind| kind.slug()).collect();
        slugs.sort_unstable();
        slugs.dedup();
        assert_eq!(slugs.len(), AiTaskKind::ALL.len(), "slugs must be unique");
        for kind in AiTaskKind::ALL {
            assert!(!kind.title().is_empty());
            assert!(!kind.slug().is_empty());
            assert!(kind.instruction().len() > 200, "{}", kind.title());
            assert!(kind.required_output_sections().len() >= 4);
        }
    }

    #[test]
    fn virtuoso_kinds_prompt_and_parse_round_trip() {
        for kind in [
            AiTaskKind::ArchitectureOracle,
            AiTaskKind::DependencyOmniscience,
            AiTaskKind::TimeTravelDebug,
            AiTaskKind::ProgramSynthesis,
            AiTaskKind::LivingDocumentation,
            AiTaskKind::CrossLanguageTranspilation,
            AiTaskKind::NaturalLanguageProgramming,
            AiTaskKind::WholeProgramRefactoring,
            AiTaskKind::SemanticMergeResolution,
        ] {
            assert!(AiTaskKind::ALL.contains(&kind), "{}", kind.title());
            let pack = ContextPack::with_default_budget("evidence", kind).with_section(
                "Evidence",
                "deterministic context",
                "test",
            );
            let prompt = compose_prompt(kind, &pack);
            assert!(prompt.contains(kind.instruction()), "{}", kind.title());
            let mut answer = String::new();
            for section in kind.required_output_sections() {
                assert!(
                    prompt.contains(&format!("## {section}")),
                    "{}",
                    kind.title()
                );
                answer.push_str(&format!("## {section}\nGrounded in evidence.\n"));
            }
            answer.push_str("VERDICT: ready for approval\nCONFIDENCE: 75\n");
            let parsed = parse_output(kind, &answer);
            assert!(parsed.is_complete(), "{}: {parsed:?}", kind.title());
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

        let deps = VerificationPlan::new_for(AiTaskKind::DependencyOmniscience, "cargo");
        assert!(
            deps.steps
                .iter()
                .any(|step| step.name == "dependency audit"
                    && step.command_line() == "cargo audit")
        );
        let synthesis = VerificationPlan::new_for(AiTaskKind::ProgramSynthesis, "npm");
        assert!(
            synthesis
                .steps
                .iter()
                .any(|step| step.name == "synthesis verification"
                    && step.command_line() == "npm test")
        );
        let time_travel = VerificationPlan::new_for(AiTaskKind::TimeTravelDebug, "go");
        assert!(
            time_travel
                .steps
                .iter()
                .any(|step| step.name == "bisect regression test")
        );
        let docs = VerificationPlan::new_for(AiTaskKind::LivingDocumentation, "cargo");
        assert!(
            docs.steps
                .iter()
                .any(|step| step.name == "documentation drift check"
                    && step.command_line() == "cargo test --doc")
        );
        let docs_npm = VerificationPlan::new_for(AiTaskKind::LivingDocumentation, "npm");
        assert!(
            docs_npm
                .steps
                .iter()
                .any(|step| step.name == "documentation drift check"
                    && step.command_line() == "npm test")
        );
        let arch = VerificationPlan::new_for(AiTaskKind::ArchitectureOracle, "cargo");
        assert!(
            arch.steps
                .iter()
                .any(|step| step.name == "architecture conformance"
                    && step.command_line().starts_with("cargo clippy"))
        );
        let transpile = VerificationPlan::new_for(AiTaskKind::CrossLanguageTranspilation, "cargo");
        assert!(
            transpile
                .steps
                .iter()
                .any(|step| step.name == "differential equivalence tests"
                    && step.command_line() == "cargo test")
        );
        let described = VerificationPlan::new_for(AiTaskKind::NaturalLanguageProgramming, "npm");
        assert!(described.steps.iter().any(
            |step| step.name == "generated behavior tests" && step.command_line() == "npm test"
        ));
        let refactor = VerificationPlan::new_for(AiTaskKind::WholeProgramRefactoring, "go");
        assert!(
            refactor
                .steps
                .iter()
                .any(|step| step.name == "whole-program build"
                    && step.command_line() == "go build ./...")
        );
        let merge = VerificationPlan::new_for(AiTaskKind::SemanticMergeResolution, "python");
        assert!(
            merge
                .steps
                .iter()
                .any(|step| step.name == "merge resolution tests"
                    && step.argv.contains(&"pytest".to_string()))
        );
        // Unknown toolchain: no invented verification for new kinds.
        let generic = VerificationPlan::new_for(AiTaskKind::ProgramSynthesis, "cobol");
        assert!(!generic.apply_allowed());
        assert_eq!(generic.steps.len(), 1);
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

    #[test]
    fn method_kinds_have_contracts_and_tool_names() {
        for method in MethodKind::ALL {
            assert!(method.instruction().len() > 200);
            assert!(method.required_output_sections().len() >= 3);
            assert_eq!(MethodKind::from_tool_name(method.tool_name()), Some(method));
        }
        assert_eq!(MethodKind::from_tool_name("ai_nope"), None);
    }

    #[test]
    fn method_prompt_and_parse_round_trip() {
        let pack = ContextPack::from_diff_context("+x", "main", &[]);
        let prompt = compose_method_prompt(MethodKind::FixDiagnostic, &pack);
        assert!(prompt.contains("## Diagnosis"));
        let parsed = parse_method_output(
            MethodKind::FixDiagnostic,
            "## Diagnosis\nType mismatch.\n## Patch\nold_text:\n```\na\n```\nnew_text:\n```\nb\n```\n## Recheck\ncargo build\n## Regression Risk\nLow.\nVERDICT: fix ready\nCONFIDENCE: 80\n",
        );
        assert!(parsed.is_complete(), "{parsed:?}");
    }

    #[test]
    fn extract_proposed_edit_reads_pairs_and_diffs() {
        let pair = "old_text:\n```rust\nlet x = 1;\n```\nnew_text:\n```rust\nlet x = 2;\n```";
        assert_eq!(
            extract_proposed_edit(pair),
            Some(("let x = 1;".to_string(), "let x = 2;".to_string()))
        );
        let diff = "```diff\n context\n-old\n+new\n```";
        assert_eq!(
            extract_proposed_edit(diff),
            Some(("context\nold".to_string(), "context\nnew".to_string()))
        );
        assert_eq!(extract_proposed_edit("no edit here"), None);
    }

    #[test]
    fn toolchain_hint_from_markers() {
        assert_eq!(toolchain_hint(["src/main.rs", "Cargo.toml"]), "cargo");
        assert_eq!(toolchain_hint(["package.json"]), "npm");
        assert_eq!(toolchain_hint(["README.md"]), "");
    }
}

// ---------- Round 40: AI settings consumption in the spine ----------
// Every AiConfig knob reaches a real decision here: context budget
// sizes packs, autonomy routes, budget caps stop work, trajectory
// thresholds act. Surfaces pass `&preferences.agent.ai` once per task
// via SpinePolicy instead of re-reading config at each site.

/// Config-bound policy for one AI task, borrowed from `AiConfig`.
pub struct SpinePolicy<'a> {
    pub config: &'a crate::config::AiConfig,
}

impl<'a> SpinePolicy<'a> {
    pub fn new(config: &'a crate::config::AiConfig) -> Self {
        Self { config }
    }
    /// Context pack sized by `context.budget_chars` (not the default).
    pub fn context_pack(&self, title: impl Into<String>, kind: AiTaskKind) -> ContextPack {
        ContextPack::new(title, kind, self.config.context.budget_chars)
    }
    /// Re-budget an existing pack (e.g. from_symbol_context) to config.
    pub fn apply_context_budget(&self, pack: &mut ContextPack) {
        pack.budget_chars = self.config.context.budget_chars;
    }
    /// Autonomy routing under the configured mode cap/floor.
    pub fn route(
        &self,
        features: &super::research::TaskFeatures,
    ) -> super::research::AutonomyDecision {
        self.config.autonomy.route(features)
    }
    /// First exceeded budget dimension, if any (stop-the-tree check).
    pub fn budget_exceeded(&self, tokens: u64, cost_cents: u64, wall_secs: u64) -> Option<&'static str> {
        self.config.budget.exceeded(tokens, cost_cents, wall_secs)
    }
    /// Budget fraction consumed, for trajectory ask-human thresholds.
    pub fn budget_fraction(&self, tokens: u64, cost_cents: u64, wall_secs: u64) -> f64 {
        self.config.budget.fraction(tokens, cost_cents, wall_secs)
    }
    /// Trajectory verdict under configured thresholds.
    pub fn trajectory_action(
        &self,
        monitor: &super::research::TrajectoryMonitor,
        tokens: u64,
        cost_cents: u64,
        wall_secs: u64,
    ) -> super::research::TrajectoryAction {
        self.config
            .trajectory
            .action(monitor, self.budget_fraction(tokens, cost_cents, wall_secs))
    }
    /// Effective per-turn wall cap: the tighter of the caller's
    /// task timeout and `budget.max_wall_secs` (0 = uncapped).
    pub fn wall_cap_secs(&self, task_timeout_secs: u64) -> u64 {
        match self.config.budget.max_wall_secs {
            0 => task_timeout_secs,
            cap => task_timeout_secs.min(cap),
        }
    }
    /// Per-server sampling token cap from `budget.max_tokens`
    /// (0 = uncapped, rendered as the 1M transport ceiling).
    pub fn sampling_token_cap(&self) -> u64 {
        if self.config.budget.max_tokens > 0 {
            self.config.budget.max_tokens
        } else {
            1_000_000
        }
    }
    /// Excerpt size for one evidence snippet: a fixed fraction of
    /// the context budget, floored so small budgets still show
    /// something and capped so one snippet cannot eat the pack.
    pub fn excerpt_chars(&self, divisor: usize) -> usize {
        (self.config.context.budget_chars / divisor.max(1)).clamp(500, 12_000)
    }
    /// Management rows for TUI/desktop: the shared AiConfig row model,
    /// so both surfaces render identical settings state.
    pub fn management_rows(&self) -> Vec<crate::config::AiSettingRow> {
        self.config.rows()
    }
    /// Verification portfolio verdict for a proof bundle (configured
    /// required kinds + confidence floor, not the spine default).
    pub fn assess_proof(
        &self,
        proof: &super::research::PatchProof,
    ) -> Result<(), String> {
        self.config.verification.assess(proof)
    }
    /// TUI/desktop management lines: summary + grouped rows, one
    /// shared rendering so both surfaces show identical state.
    pub fn management_lines(&self) -> Vec<String> {
        let mut lines = vec![self.config.summary_line()];
        let mut group = "";
        for row in self.management_rows() {
            if row.group != group {
                group = row.group;
                lines.push(format!("— {group} —"));
            }
            lines.push(format!("{}: {}  ({})", row.label, row.value, row.hint));
        }
        lines
    }
}

impl ContextPack {
    /// Pack sized directly from config (call-site shorthand).
    pub fn with_config_budget(
        title: impl Into<String>,
        kind: AiTaskKind,
        config: &crate::config::AiConfig,
    ) -> Self {
        SpinePolicy::new(config).context_pack(title, kind)
    }
}

#[cfg(test)]
mod spine_policy_tests {
    use super::*;
    use crate::config::{AiConfig, AutonomyMode, BudgetPreset};

    #[test]
    fn config_knobs_change_spine_behavior() {
        let mut cfg = AiConfig::default();
        cfg.context.budget_chars = 1_234;
        cfg.budget.apply_preset(BudgetPreset::Frugal);
        cfg.autonomy.mode = AutonomyMode::AgentlessFirst;
        let policy = SpinePolicy::new(&cfg);
        let pack = policy.context_pack("t", AiTaskKind::IntentArchaeology);
        assert_eq!(pack.budget_chars, 1_234);
        assert_eq!(
            ContextPack::with_config_budget("t", AiTaskKind::IntentArchaeology, &cfg)
                .budget_chars,
            1_234
        );
        assert_eq!(policy.budget_exceeded(200_001, 0, 0), Some("token budget"));
        assert_eq!(policy.budget_exceeded(1, 0, 0), None);
        assert!(policy.budget_fraction(100_000, 0, 0) > 0.4);
        // AgentlessFirst caps any route at Agentless.
        let features = super::super::research::TaskFeatures {
            blast_radius: 20,
            ..Default::default()
        };
        assert_eq!(
            policy.route(&features).level,
            super::super::research::AutonomyLevel::Agentless
        );
        assert!(!policy.management_rows().is_empty());
        // Wall/token caps + excerpt sizing follow config (round 42).
        assert_eq!(policy.wall_cap_secs(86_400), cfg.budget.max_wall_secs.min(86_400));
        assert_eq!(policy.sampling_token_cap(), cfg.budget.max_tokens);
        assert_eq!(policy.excerpt_chars(4), 500); // 1234/4 floored
        let mut open = AiConfig::default();
        open.budget.max_wall_secs = 0;
        open.budget.max_tokens = 0;
        assert_eq!(SpinePolicy::new(&open).wall_cap_secs(600), 600);
        assert_eq!(SpinePolicy::new(&open).sampling_token_cap(), 1_000_000);
        // Trajectory disabled in config => always Continue.
        cfg.trajectory.enabled = false;
        let monitor = super::super::research::TrajectoryMonitor::default();
        assert_eq!(
            SpinePolicy::new(&cfg).trajectory_action(&monitor, 0, 0, 0),
            super::super::research::TrajectoryAction::Continue
        );
    }
}
