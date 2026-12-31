//! AI menu entries invented on the fly (UE-201..UE-220).
//!
//! Menus used to be fixed lists. This module is the shared-core model for
//! *dynamic* menu entries: at menu-open time the caller snapshots the
//! editor context (file, symbol under the caret, selection, diagnostics,
//! git state) into a [`MenuContext`], and [`generate`] invents entries
//! tailored to that exact context — "AI: fix the error at line 42",
//! "AI: generate tests for `parse_header`", "AI: replace the `unwrap()`
//! on line 17 with error handling". Titles, descriptions and the prompt
//! payload are composed from the context, never picked from a static list.
//!
//! Generation is local heuristics only, so menu open never waits on a
//! model (60-second rule: menus feel instant). Model enrichment/re-ranking
//! is a later round; the entry model already carries everything an
//! enricher would need. Selecting an entry hands its prompt to the
//! existing agent, so the normal permission/approval flow governs every
//! edit — an invented entry can never auto-apply anything.
//!
//! Both surfaces share this generator through `App`: the command palette
//! and editor context menu (TUI + desktop, via the palette), plus the
//! desktop explorer/tab/search context menus.

/// Where the menu was opened from. The origin shapes which entries are
/// invented (a tab menu talks about the whole file, an editor menu about
/// the caret).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuOrigin {
    #[default]
    Editor,
    Palette,
    Explorer,
    Tab,
    Search,
}

/// What selecting the entry may do. Shown in the menu hint so the user
/// knows before picking; the prompt itself carries the matching guardrail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    /// Explain/analyse only; the prompt forbids edits.
    ReadOnly,
    /// May edit code, through the agent's permission flow.
    Edit,
    /// May edit and run tests/commands, through the permission flow.
    EditAndRun,
}

impl Risk {
    pub fn label(self) -> &'static str {
        match self {
            Risk::ReadOnly => "read-only",
            Risk::Edit => "edits via approval",
            Risk::EditAndRun => "edits + runs via approval",
        }
    }

    fn guardrail(self) -> &'static str {
        match self {
            Risk::ReadOnly => "This is an explanation task: do not edit any file, just answer.",
            Risk::Edit => {
                "Make the smallest change that does this well, keep the existing style, \
                 and show me the diff for approval before applying anything."
            }
            Risk::EditAndRun => {
                "Make the smallest change that does this well, keep the existing style, \
                 show me the diff for approval before applying anything, then run the \
                 relevant tests/checks and report the result."
            }
        }
    }
}

/// One menu entry invented for the current context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InventedEntry {
    /// Menu label, always prefixed `✦ AI: ` so invented entries are
    /// recognisable (and fuzzy-searchable by "AI") in every menu.
    pub title: String,
    /// One-line description for the hint/footer.
    pub description: String,
    /// The composed prompt handed to the agent when selected.
    pub prompt: String,
    /// Grouping label: Fix, Explain, Test, Refactor, Document, Review, …
    pub category: &'static str,
    pub risk: Risk,
}

impl InventedEntry {
    /// Hint text: description plus risk, e.g. "… · read-only".
    pub fn hint(&self) -> String {
        format!("{} · {}", self.description, self.risk.label())
    }
}

/// One diagnostic, flattened from the LSP layer so core stays decoupled.
#[derive(Clone, Debug, Default)]
pub struct DiagSummary {
    /// 0-based line.
    pub line: usize,
    /// 1 error, 2 warning, 3 information, 4 hint.
    pub severity: u8,
    pub message: String,
    pub source: String,
}

/// Everything the generator may look at. Built by `App` at menu-open time
/// from live state; plain data so both surfaces (and tests) share it.
#[derive(Clone, Debug, Default)]
pub struct MenuContext {
    pub origin: MenuOrigin,
    /// Display name of the file, e.g. `app.rs` ("" when no editor).
    pub file_name: String,
    /// Workspace-relative path when known, else the file name.
    pub rel_path: String,
    /// Language label from the editor, e.g. `Rust` ("" when unknown).
    pub language: String,
    /// Symbol under the caret and its kind label, when there is one.
    pub symbol: Option<(String, String)>,
    /// Selected text ("" when nothing is selected). Capped by the caller;
    /// the generator caps again before putting any of it in a prompt.
    pub selection: String,
    /// 0-based caret line.
    pub caret_line: usize,
    /// Text of the caret line ("" when unknown).
    pub caret_line_text: String,
    /// Diagnostics for the active file.
    pub diagnostics: Vec<DiagSummary>,
    /// Current git branch, when the workspace is a repo.
    pub git_branch: Option<String>,
    /// The active buffer has unsaved changes.
    pub dirty: bool,
    /// Search query, when the menu came from search results.
    pub query: Option<String>,
}

/// Hard ceiling whatever the setting says: menus stay scannable.
pub const MAX_ENTRIES: usize = 24;
/// Selection excerpt ceiling inside a composed prompt.
const PROMPT_EXCERPT_CHARS: usize = 1_500;

fn excerpt(text: &str, cap: usize) -> String {
    if text.chars().count() <= cap {
        return text.to_string();
    }
    let cut: String = text.chars().take(cap).collect();
    format!("{cut}\n… [truncated]")
}

fn first_line(text: &str, cap: usize) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    if line.chars().count() <= cap {
        line.to_string()
    } else {
        let cut: String = line.chars().take(cap).collect();
        format!("{cut}…")
    }
}

impl MenuContext {
    fn extension(&self) -> String {
        self.file_name
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .unwrap_or_default()
    }

    fn is_test_file(&self) -> bool {
        let name = self.file_name.to_ascii_lowercase();
        name.contains("test") || name.contains("spec") || self.rel_path.contains("/tests/")
    }

    fn whereabouts(&self) -> String {
        if self.rel_path.is_empty() {
            "the current buffer".to_string()
        } else {
            format!("`{}` line {}", self.rel_path, self.caret_line + 1)
        }
    }

    /// Compose a full agent prompt: task, context block, risk guardrail.
    fn prompt(&self, task: &str, risk: Risk) -> String {
        let mut out = String::from(task);
        out.push_str("\n\nContext: ");
        out.push_str(&self.whereabouts());
        if !self.language.is_empty() {
            out.push_str(&format!(" ({})", self.language));
        }
        if let Some((symbol, kind)) = &self.symbol {
            out.push_str(&format!(", symbol `{symbol}` ({kind})"));
        }
        if let Some(branch) = &self.git_branch {
            out.push_str(&format!(", git branch `{branch}`"));
        }
        out.push('.');
        if !self.selection.trim().is_empty() {
            out.push_str(&format!(
                "\n\nSelected code:\n```\n{}\n```",
                excerpt(self.selection.trim(), PROMPT_EXCERPT_CHARS)
            ));
        } else if !self.caret_line_text.trim().is_empty() {
            out.push_str(&format!(
                "\n\nCaret line:\n```\n{}\n```",
                first_line(&self.caret_line_text, 300)
            ));
        }
        out.push_str("\n\n");
        out.push_str(risk.guardrail());
        out
    }

    fn entry(
        &self,
        title: String,
        description: String,
        task: &str,
        category: &'static str,
        risk: Risk,
    ) -> InventedEntry {
        InventedEntry {
            title: format!("✦ AI: {title}"),
            description,
            prompt: self.prompt(task, risk),
            category,
            risk,
        }
    }
}

/// Invent entries for `ctx`, best first, at most `cap` of them.
/// Pure and allocation-light: safe to call on every menu open.
pub fn generate(ctx: &MenuContext, cap: usize) -> Vec<InventedEntry> {
    let cap = cap.min(MAX_ENTRIES);
    if cap == 0 {
        return Vec::new();
    }
    // (score, entry); higher score surfaces first, ties keep push order.
    let mut scored: Vec<(i32, InventedEntry)> = Vec::new();
    let mut push = |score: i32, entry: InventedEntry| scored.push((score, entry));

    let symbol = ctx.symbol.as_ref().map(|(name, _)| name.as_str());
    let selection = ctx.selection.trim();
    let has_selection = !selection.is_empty();
    let sel_lines = if has_selection {
        selection.lines().count()
    } else {
        0
    };
    let file = if ctx.file_name.is_empty() {
        "this file"
    } else {
        ctx.file_name.as_str()
    };

    // ---- diagnostics: a problem at the caret outranks everything ----
    let errors: Vec<&DiagSummary> = ctx.diagnostics.iter().filter(|d| d.severity == 1).collect();
    let warnings = ctx.diagnostics.iter().filter(|d| d.severity == 2).count();
    if let Some(d) = ctx
        .diagnostics
        .iter()
        .filter(|d| d.line == ctx.caret_line)
        .min_by_key(|d| d.severity)
    {
        let what = if d.severity == 1 {
            "error"
        } else {
            "diagnostic"
        };
        push(
            100,
            ctx.entry(
                format!("fix the {what} at line {}", d.line + 1),
                first_line(&d.message, 90),
                &format!(
                    "Fix this {what} at {} line {}: {}{}",
                    ctx.rel_path,
                    d.line + 1,
                    d.message,
                    if d.source.is_empty() {
                        String::new()
                    } else {
                        format!(" [{}]", d.source)
                    }
                ),
                "Fix",
                Risk::EditAndRun,
            ),
        );
        push(
            95,
            ctx.entry(
                format!("explain the {what} at line {}", d.line + 1),
                "What it means and why it fired here".to_string(),
                &format!(
                    "Explain this {what} at {} line {} in plain terms: {}. \
                     Say what triggered it and what the usual fixes are.",
                    ctx.rel_path,
                    d.line + 1,
                    d.message
                ),
                "Explain",
                Risk::ReadOnly,
            ),
        );
    }
    if errors.len() > 1 {
        push(
            90,
            ctx.entry(
                format!("fix all {} errors in {file}", errors.len()),
                "Work through every error diagnostic in this file".to_string(),
                &format!(
                    "Fix all {} error diagnostics in {}:\n{}",
                    errors.len(),
                    ctx.rel_path,
                    errors
                        .iter()
                        .take(12)
                        .map(|d| format!("- line {}: {}", d.line + 1, first_line(&d.message, 160)))
                        .collect::<Vec<_>>()
                        .join("\n")
                ),
                "Fix",
                Risk::EditAndRun,
            ),
        );
    } else if warnings >= 3 {
        push(
            55,
            ctx.entry(
                format!("clean up the {warnings} warnings in {file}"),
                "Address the warning diagnostics in this file".to_string(),
                &format!(
                    "Clean up the {warnings} warning diagnostics in {}, \
                     skipping any that are deliberate and saying which.",
                    ctx.rel_path
                ),
                "Fix",
                Risk::EditAndRun,
            ),
        );
    }

    // ---- pattern detectors on the selection / caret line ----
    let probe: &str = if has_selection {
        selection
    } else {
        ctx.caret_line_text.trim()
    };
    let probe_where = if has_selection {
        "in the selection".to_string()
    } else {
        format!("on line {}", ctx.caret_line + 1)
    };
    let patterns: &[(&str, &str, &str, &'static str, Risk)] = &[
        (
            ".unwrap()",
            "replace the unwrap() {where} with proper error handling",
            "Propagate or handle the error instead of panicking",
            "Refactor",
            Risk::EditAndRun,
        ),
        (
            ".expect(",
            "replace the expect() {where} with proper error handling",
            "Turn the panic path into a handled error",
            "Refactor",
            Risk::EditAndRun,
        ),
        (
            "unsafe",
            "audit the unsafe code {where}",
            "Check the invariants the unsafe block relies on",
            "Review",
            Risk::ReadOnly,
        ),
        (
            "TODO",
            "implement the TODO {where}",
            "Do the work the TODO describes",
            "Implement",
            Risk::EditAndRun,
        ),
        (
            "FIXME",
            "fix the FIXME {where}",
            "Address the known problem marked here",
            "Fix",
            Risk::EditAndRun,
        ),
        (
            "panic!(",
            "replace the panic! {where} with a recoverable error",
            "Make this failure path recoverable",
            "Refactor",
            Risk::EditAndRun,
        ),
        (
            ".clone()",
            "check whether the clone() {where} can be avoided",
            "Borrow instead of cloning, if it is safe",
            "Refactor",
            Risk::Edit,
        ),
        (
            "println!",
            "replace the println! {where} with proper logging/output",
            "Route this through the project's logging",
            "Refactor",
            Risk::Edit,
        ),
        (
            "async fn",
            "review the async function {where} for blocking calls",
            "Look for blocking work on the async path",
            "Review",
            Risk::ReadOnly,
        ),
        (
            ".await",
            "check the await {where} for cancellation safety",
            "What happens if this future is dropped mid-await",
            "Review",
            Risk::ReadOnly,
        ),
    ];
    for (needle, title, description, category, risk) in patterns {
        if probe.contains(needle) {
            push(
                80,
                ctx.entry(
                    title.replace("{where}", &probe_where),
                    description.to_string(),
                    &format!(
                        "In {} {}, {}: `{}`.",
                        ctx.rel_path,
                        probe_where,
                        title.replace("{where}", "").trim(),
                        first_line(probe, 200)
                    ),
                    category,
                    *risk,
                ),
            );
        }
    }
    if probe.to_ascii_uppercase().contains("SELECT ")
        || probe.to_ascii_uppercase().contains("INSERT INTO")
    {
        push(
            78,
            ctx.entry(
                format!("check the SQL {probe_where} for injection/parameterisation"),
                "Verify values are bound, not interpolated".to_string(),
                &format!(
                    "Review the SQL {} in {} for injection risks and parameterise \
                     any interpolated values.",
                    probe_where, ctx.rel_path
                ),
                "Review",
                Risk::Edit,
            ),
        );
    }

    // ---- selection-shaped entries ----
    if has_selection {
        push(
            70,
            ctx.entry(
                format!("explain the selected {sel_lines} line(s)"),
                "What this code does, step by step".to_string(),
                "Explain the selected code: what it does, its inputs/outputs, \
                 and anything surprising about it.",
                "Explain",
                Risk::ReadOnly,
            ),
        );
        push(
            65,
            ctx.entry(
                format!("refactor the selected {sel_lines} line(s) for clarity"),
                "Same behaviour, easier to read".to_string(),
                "Refactor the selected code for clarity without changing its \
                 behaviour or public surface.",
                "Refactor",
                Risk::EditAndRun,
            ),
        );
        if sel_lines >= 8 {
            push(
                62,
                ctx.entry(
                    "extract a named function from the selection".to_string(),
                    "Pull the selected block into its own function".to_string(),
                    "Extract the selected block into a well-named function, \
                     passing what it needs and returning what it produces.",
                    "Refactor",
                    Risk::EditAndRun,
                ),
            );
        }
        push(
            60,
            ctx.entry(
                "generate tests for the selection".to_string(),
                "Cover the selected code's behaviour and edges".to_string(),
                "Write tests covering the selected code's main behaviour and \
                 its edge cases, in this project's existing test style.",
                "Test",
                Risk::EditAndRun,
            ),
        );
        push(
            58,
            ctx.entry(
                "find bugs in the selection".to_string(),
                "Hunt for defects, edge cases and panics".to_string(),
                "Review the selected code adversarially: list concrete bugs, \
                 edge cases and failure modes you can point at, worst first.",
                "Review",
                Risk::ReadOnly,
            ),
        );
    }

    // ---- symbol-shaped entries ----
    if let Some(name) = symbol {
        let kind = ctx
            .symbol
            .as_ref()
            .map(|(_, k)| k.as_str())
            .unwrap_or("symbol");
        if !ctx.is_test_file() {
            push(
                68,
                ctx.entry(
                    format!("generate tests for `{name}`"),
                    format!("Unit tests for this {kind}"),
                    &format!(
                        "Write unit tests for `{name}` in {} covering its main \
                         behaviour and edge cases, in this project's test style.",
                        ctx.rel_path
                    ),
                    "Test",
                    Risk::EditAndRun,
                ),
            );
        }
        push(
            66,
            ctx.entry(
                format!("explain `{name}`"),
                format!("What this {kind} does and who uses it"),
                &format!(
                    "Explain `{name}` in {}: what it does, who calls it, and \
                     anything a maintainer should know before changing it.",
                    ctx.rel_path
                ),
                "Explain",
                Risk::ReadOnly,
            ),
        );
        push(
            64,
            ctx.entry(
                format!("document `{name}`"),
                format!("Write the doc comment for this {kind}"),
                &format!(
                    "Write a doc comment for `{name}` in {} in the project's \
                     existing documentation style.",
                    ctx.rel_path
                ),
                "Document",
                Risk::Edit,
            ),
        );
        push(
            52,
            ctx.entry(
                format!("find code similar to `{name}`"),
                "Look for duplicates that could share an implementation".to_string(),
                &format!(
                    "Search the project for code similar to `{name}` in {} and \
                     report duplicates or near-duplicates worth unifying.",
                    ctx.rel_path
                ),
                "Review",
                Risk::ReadOnly,
            ),
        );
        push(
            50,
            ctx.entry(
                format!("what breaks if `{name}` changes?"),
                "Impact analysis before a refactor".to_string(),
                &format!(
                    "Analyse the impact of changing `{name}` in {}: list its \
                     callers/dependents and what each relies on.",
                    ctx.rel_path
                ),
                "Review",
                Risk::ReadOnly,
            ),
        );
    }

    // ---- file-kind entries ----
    let ext = ctx.extension();
    let lower_name = ctx.file_name.to_ascii_lowercase();
    if ctx.is_test_file() {
        push(
            63,
            ctx.entry(
                format!("find untested paths behind {file}"),
                "What the code under test does that no test covers".to_string(),
                &format!(
                    "Compare {} with the code it tests and list the important \
                     behaviours/paths that have no test coverage.",
                    ctx.rel_path
                ),
                "Test",
                Risk::ReadOnly,
            ),
        );
        push(
            57,
            ctx.entry(
                format!("add edge-case tests to {file}"),
                "Boundary, empty and error cases".to_string(),
                &format!(
                    "Add edge-case tests to {} (boundary values, empty inputs, \
                     error paths) in the file's existing style.",
                    ctx.rel_path
                ),
                "Test",
                Risk::EditAndRun,
            ),
        );
    }
    match lower_name.as_str() {
        "cargo.toml" => {
            push(
                67,
                ctx.entry(
                    "audit the dependencies in Cargo.toml".to_string(),
                    "Outdated, unused or heavyweight crates".to_string(),
                    "Audit the dependencies in Cargo.toml: which look outdated, \
                     unused, duplicated or disproportionately heavy, and what \
                     you would change.",
                    "Review",
                    Risk::ReadOnly,
                ),
            );
            push(
                54,
                ctx.entry(
                    "explain the feature flags in Cargo.toml".to_string(),
                    "What each feature turns on".to_string(),
                    "Explain each feature flag in Cargo.toml and what code it \
                     enables.",
                    "Explain",
                    Risk::ReadOnly,
                ),
            );
        }
        "cargo.lock" | "package-lock.json" | "yarn.lock" | "poetry.lock" => {
            push(
                67,
                ctx.entry(
                    format!("explain what changed in {file}"),
                    "Lockfiles are generated — summarise, don't hand-edit".to_string(),
                    &format!(
                        "Summarise what {} currently pins and anything unusual \
                         in it. Do not hand-edit a lockfile.",
                        ctx.rel_path
                    ),
                    "Explain",
                    Risk::ReadOnly,
                ),
            );
        }
        "dockerfile" => {
            push(
                67,
                ctx.entry(
                    "review the Dockerfile for size and caching".to_string(),
                    "Layer order, cache hits, image size".to_string(),
                    "Review the Dockerfile for image size, layer caching and \
                     build speed, and propose concrete improvements.",
                    "Review",
                    Risk::Edit,
                ),
            );
        }
        _ => {}
    }
    match ext.as_str() {
        "md" | "markdown" | "txt" | "rst" => {
            push(
                61,
                ctx.entry(
                    format!("tighten the writing in {file}"),
                    "Clearer and shorter, same meaning".to_string(),
                    &format!(
                        "Tighten the writing in {}: clearer and shorter without \
                         losing meaning or changing facts.",
                        ctx.rel_path
                    ),
                    "Document",
                    Risk::Edit,
                ),
            );
            push(
                53,
                ctx.entry(
                    format!("check {file} against the code it describes"),
                    "Flag claims the code no longer matches".to_string(),
                    &format!(
                        "Check {} against the current code and list any claims \
                         that are stale or wrong.",
                        ctx.rel_path
                    ),
                    "Review",
                    Risk::ReadOnly,
                ),
            );
        }
        "json" | "toml" | "yaml" | "yml" | "ini" => {
            push(
                61,
                ctx.entry(
                    format!("explain the settings in {file}"),
                    "What each key controls".to_string(),
                    &format!(
                        "Explain the settings in {}: what each key controls and \
                         which values look non-default or risky.",
                        ctx.rel_path
                    ),
                    "Explain",
                    Risk::ReadOnly,
                ),
            );
            push(
                53,
                ctx.entry(
                    format!("validate {file} for mistakes"),
                    "Typos, dead keys, inconsistent values".to_string(),
                    &format!(
                        "Validate {} for mistakes: misspelled or dead keys, \
                         inconsistent values, and anything the consuming code \
                         would ignore.",
                        ctx.rel_path
                    ),
                    "Review",
                    Risk::ReadOnly,
                ),
            );
        }
        "sql" => {
            push(
                61,
                ctx.entry(
                    format!("optimise the query in {file}"),
                    "Indexes, scans and join order".to_string(),
                    &format!(
                        "Review the SQL in {} for performance: missing indexes, \
                     full scans, and join order, with concrete rewrites.",
                        ctx.rel_path
                    ),
                    "Refactor",
                    Risk::Edit,
                ),
            );
        }
        "html" | "css" | "scss" => {
            push(
                61,
                ctx.entry(
                    format!("check {file} for accessibility problems"),
                    "Labels, contrast, focus order, semantics".to_string(),
                    &format!(
                        "Check {} for accessibility problems (labels, contrast, \
                         focus order, semantic markup) and list fixes.",
                        ctx.rel_path
                    ),
                    "Review",
                    Risk::ReadOnly,
                ),
            );
        }
        "sh" | "bash" | "zsh" => {
            push(
                61,
                ctx.entry(
                    format!("harden the shell script {file}"),
                    "Quoting, set -euo pipefail, error paths".to_string(),
                    &format!(
                        "Harden {}: quoting bugs, missing error handling, and \
                         unsafe expansions, keeping its interface the same.",
                        ctx.rel_path
                    ),
                    "Refactor",
                    Risk::Edit,
                ),
            );
        }
        _ => {}
    }

    // ---- origin-shaped entries ----
    match ctx.origin {
        MenuOrigin::Explorer | MenuOrigin::Tab => {
            push(
                72,
                ctx.entry(
                    format!("explain {file}"),
                    "What this file is for and how it fits in".to_string(),
                    &format!(
                        "Explain {}: its purpose, its main pieces, and how it \
                         fits into the project.",
                        ctx.rel_path
                    ),
                    "Explain",
                    Risk::ReadOnly,
                ),
            );
            push(
                69,
                ctx.entry(
                    format!("review {file} for bugs"),
                    "A focused defect hunt in this file".to_string(),
                    &format!(
                        "Review {} adversarially for concrete bugs and failure \
                         modes, worst first, citing lines.",
                        ctx.rel_path
                    ),
                    "Review",
                    Risk::ReadOnly,
                ),
            );
            if !ctx.is_test_file() {
                push(
                    59,
                    ctx.entry(
                        format!("generate tests for {file}"),
                        "Cover this file's public behaviour".to_string(),
                        &format!(
                            "Write tests covering the public behaviour of {}, \
                             in this project's existing test style.",
                            ctx.rel_path
                        ),
                        "Test",
                        Risk::EditAndRun,
                    ),
                );
            }
        }
        MenuOrigin::Search => {
            if let Some(query) = &ctx.query {
                let q = first_line(query, 60);
                push(
                    74,
                    ctx.entry(
                        format!("explain the matches for `{q}`"),
                        "Why these hits exist and which matter".to_string(),
                        &format!(
                            "I searched the project for `{q}`. Explain what the \
                             matches are for, which are load-bearing, and any \
                             that look like leftovers."
                        ),
                        "Explain",
                        Risk::ReadOnly,
                    ),
                );
                push(
                    64,
                    ctx.entry(
                        format!("refactor the `{q}` matches consistently"),
                        "One consistent change across every hit".to_string(),
                        &format!(
                            "Look at every project match for `{q}` and propose \
                             one consistent refactor across them, listing each \
                             site before changing anything."
                        ),
                        "Refactor",
                        Risk::EditAndRun,
                    ),
                );
            }
        }
        MenuOrigin::Editor | MenuOrigin::Palette => {}
    }

    // ---- git / dirty-buffer entries ----
    if ctx.dirty {
        push(
            56,
            ctx.entry(
                format!("review my unsaved changes in {file}"),
                "Sanity-check the edits in this buffer".to_string(),
                &format!(
                    "Review my unsaved changes in {} for mistakes before I \
                     save/commit them.",
                    ctx.rel_path
                ),
                "Review",
                Risk::ReadOnly,
            ),
        );
    }
    if let Some(branch) = &ctx.git_branch {
        if branch != "main" && branch != "master" {
            push(
                48,
                ctx.entry(
                    format!("draft a commit message for branch `{branch}`"),
                    "From the current diff, in the repo's style".to_string(),
                    &format!(
                        "Draft a commit message for the current changes on \
                         branch `{branch}`, matching this repo's commit style. \
                         Do not commit anything."
                    ),
                    "Document",
                    Risk::ReadOnly,
                ),
            );
        }
        push(
            46,
            ctx.entry(
                "summarise what changed in the working tree".to_string(),
                "A plain-English diff summary".to_string(),
                "Summarise the current working-tree changes in plain English, \
                 grouped by area, and flag anything that looks accidental.",
                "Review",
                Risk::ReadOnly,
            ),
        );
    }

    // ---- always-useful fallbacks, so the menu is never empty ----
    if !ctx.file_name.is_empty() && symbol.is_none() && !has_selection {
        push(
            44,
            ctx.entry(
                format!("explain {file} around line {}", ctx.caret_line + 1),
                "What the code near the caret does".to_string(),
                &format!(
                    "Explain the code around line {} of {} and how it connects \
                     to the rest of the file.",
                    ctx.caret_line + 1,
                    ctx.rel_path
                ),
                "Explain",
                Risk::ReadOnly,
            ),
        );
    }
    push(
        40,
        ctx.entry(
            "invent more actions for this context".to_string(),
            "Ask the agent to propose further tailored actions".to_string(),
            "Look at the current file/caret context and propose a short list \
             of further actions tailored to it that a menu could offer, each \
             with a one-line why. Do not carry any of them out yet.",
            "Invent",
            Risk::ReadOnly,
        ),
    );

    // Rank: score desc, stable for ties; dedupe identical titles.
    let mut indexed: Vec<(usize, i32, InventedEntry)> = scored
        .into_iter()
        .enumerate()
        .map(|(i, (score, entry))| (i, score, entry))
        .collect();
    indexed.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<InventedEntry> = Vec::new();
    for (_, _, entry) in indexed {
        if seen.contains(&entry.title) {
            continue;
        }
        seen.push(entry.title.clone());
        out.push(entry);
        if out.len() >= cap {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> MenuContext {
        MenuContext {
            origin: MenuOrigin::Editor,
            file_name: "app.rs".into(),
            rel_path: "src/app.rs".into(),
            language: "Rust".into(),
            caret_line: 41,
            ..Default::default()
        }
    }

    #[test]
    fn diagnostic_at_caret_invents_fix_first() {
        let mut c = ctx();
        c.diagnostics.push(DiagSummary {
            line: 41,
            severity: 1,
            message: "mismatched types".into(),
            source: "rustc".into(),
        });
        let entries = generate(&c, 8);
        assert!(entries[0].title.contains("fix the error at line 42"));
        assert!(entries[0].prompt.contains("mismatched types"));
        assert_eq!(entries[0].risk, Risk::EditAndRun);
    }

    #[test]
    fn symbol_and_selection_shape_the_menu() {
        let mut c = ctx();
        c.symbol = Some(("parse_header".into(), "function".into()));
        c.selection = "let x = value.unwrap();\n".repeat(3);
        let entries = generate(&c, 12);
        let titles: Vec<&str> = entries.iter().map(|e| e.title.as_str()).collect();
        assert!(
            titles
                .iter()
                .any(|t| t.contains("generate tests for `parse_header`"))
        );
        assert!(titles.iter().any(|t| t.contains("unwrap()")));
        assert!(titles.iter().all(|t| t.starts_with("✦ AI: ")));
    }

    #[test]
    fn cap_and_zero_cap_hold() {
        let mut c = ctx();
        c.symbol = Some(("f".into(), "function".into()));
        c.selection = "x".repeat(50);
        assert_eq!(generate(&c, 3).len(), 3);
        assert!(generate(&c, 0).is_empty());
        assert!(generate(&c, 999).len() <= MAX_ENTRIES);
    }

    #[test]
    fn read_only_entries_forbid_edits_in_prompt() {
        let entries = generate(&ctx(), 8);
        for e in &entries {
            if e.risk == Risk::ReadOnly {
                assert!(e.prompt.contains("do not edit any file"), "{}", e.title);
            } else {
                assert!(e.prompt.contains("approval"), "{}", e.title);
            }
        }
    }

    #[test]
    fn file_kind_and_origin_entries_appear() {
        let mut c = ctx();
        c.file_name = "Cargo.toml".into();
        c.rel_path = "Cargo.toml".into();
        c.origin = MenuOrigin::Explorer;
        let titles: Vec<String> = generate(&c, 12).into_iter().map(|e| e.title).collect();
        assert!(titles.iter().any(|t| t.contains("audit the dependencies")));
        assert!(titles.iter().any(|t| t.contains("explain Cargo.toml")));
    }

    #[test]
    fn selection_excerpt_is_capped_in_prompt() {
        let mut c = ctx();
        c.selection = "y".repeat(10_000);
        for e in generate(&c, 12) {
            assert!(e.prompt.len() < 4_000, "{}", e.title);
        }
    }
}
