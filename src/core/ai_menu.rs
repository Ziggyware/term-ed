//! AI menu entries invented on the fly (UE-201..UE-228).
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
//! model (60-second rule: menus feel instant). Model enrichment runs
//! behind it (UE-400): [`enrichment_request`] builds the prompt and a
//! context fingerprint at menu-open time, the caller runs the model
//! asynchronously, and [`apply_enrichment`] merges the result in —
//! discarding it if the context moved on meanwhile. Selecting an entry
//! hands its prompt to the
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
    /// UE-221: menu opened from a terminal pane.
    Terminal,
    /// UE-222: menu opened from the problems/diagnostics panel.
    Problems,
    /// UE-223: menu opened from the git/source-control panel.
    Git,
    /// UE-224: menu opened from the agent conversation panel.
    Agent,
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
    /// Authority ordering: `ReadOnly` < `Edit` < `EditAndRun`.
    pub fn rank(self) -> u8 {
        match self {
            Risk::ReadOnly => 0,
            Risk::Edit => 1,
            Risk::EditAndRun => 2,
        }
    }

    /// This risk, gated down to at most `max`. Model-suggested entries
    /// pass through here so a model can never arm more authority than
    /// the caller granted (UE-400).
    pub fn capped_at(self, max: Risk) -> Risk {
        if self.rank() <= max.rank() { self } else { max }
    }

    /// Parse a model-emitted risk token (`read-only`, `edit`,
    /// `edit-and-run`, plus common spellings); `None` for anything
    /// else, so unrecognised text stays description, not authority.
    pub fn from_token(token: &str) -> Option<Risk> {
        match token.trim().to_ascii_lowercase().as_str() {
            "read-only" | "readonly" | "read" => Some(Risk::ReadOnly),
            "edit" => Some(Risk::Edit),
            "edit-and-run" | "edit+run" | "edit_and_run" | "run" => Some(Risk::EditAndRun),
            _ => None,
        }
    }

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
    /// UE-221: recent terminal output (tail only; the generator caps and
    /// redacts it again before any of it reaches a prompt).
    pub terminal_tail: String,
    /// UE-221: terminal pane title / last command label ("" when unknown).
    pub terminal_title: String,
    /// UE-223: number of changed files in the working tree.
    pub changed_files: usize,
    /// UE-223: number of buffers with unsaved changes.
    pub dirty_buffers: usize,
    /// UE-224: agent state label, e.g. `idle`, `running`, `awaiting approval`
    /// ("" when unknown).
    pub agent_state: String,
    /// UE-224: number of entries in the agent conversation so far.
    pub agent_entries: usize,
    /// UE-227: lines covered by a box/multi-cursor selection (0/1 = none).
    pub box_lines: usize,
    /// UE-227: active find query ("" when no find is active).
    pub find_query: String,
    /// UE-227: number of matches for `find_query` in the active buffer.
    pub find_matches: usize,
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

/// UE-225: per-origin entry cap derived from the user's configured `base`.
///
/// Roomy surfaces (editor, palette, and the UE-221..224 panels, which are
/// dedicated lists the user opened on purpose) get the full `base`.
/// Context menus (explorer/tab/search) are overlays on other content, so
/// they are capped at 6 to stay scannable. The result is clamped to
/// `1..=MAX_ENTRIES`, except `base == 0` stays 0 (feature off everywhere).
pub fn origin_cap(origin: MenuOrigin, base: usize) -> usize {
    if base == 0 {
        return 0;
    }
    let capped = match origin {
        MenuOrigin::Editor
        | MenuOrigin::Palette
        | MenuOrigin::Terminal
        | MenuOrigin::Problems
        | MenuOrigin::Git
        | MenuOrigin::Agent => base,
        MenuOrigin::Explorer | MenuOrigin::Tab | MenuOrigin::Search => base.min(6),
    };
    capped.clamp(1, MAX_ENTRIES)
}

/// Normalised pick-history key (UE-226): the `✦ AI: ` prefix, backtick-quoted
/// spans (symbol/file/query names) and digit runs (line numbers, counts) are
/// removed and whitespace collapsed, so "generate tests for `foo`" and
/// "generate tests for `bar`" count as the same action.
fn normalize_pick_key(title: &str) -> String {
    let title = title.strip_prefix("✦ AI: ").unwrap_or(title);
    let mut out = String::new();
    let mut in_backticks = false;
    let mut last_was_space = true; // also trims leading whitespace
    for ch in title.chars() {
        if ch == '`' {
            in_backticks = !in_backticks;
            continue;
        }
        if in_backticks || ch.is_ascii_digit() {
            continue;
        }
        if ch.is_whitespace() {
            if !last_was_space {
                out.push(' ');
                last_was_space = true;
            }
            continue;
        }
        out.extend(ch.to_lowercase());
        last_was_space = false;
    }
    out.trim_end().to_string()
}

/// UE-226: how often the user has picked each invented action, keyed by
/// normalised title (see `normalize_pick_key`). Persist via
/// [`PickHistory::pairs`] / [`PickHistory::from_pairs`]; feed back into
/// [`generate_ranked`] so frequently picked actions surface sooner.
#[derive(Clone, Debug, Default)]
pub struct PickHistory {
    /// (normalised key, pick count) in first-recorded order.
    counts: Vec<(String, u32)>,
}

impl PickHistory {
    /// Note that the user picked the entry with this (full) title.
    pub fn record(&mut self, title: &str) {
        let key = normalize_pick_key(title);
        if key.is_empty() {
            return;
        }
        if let Some((_, count)) = self.counts.iter_mut().find(|(k, _)| *k == key) {
            *count = count.saturating_add(1);
        } else {
            self.counts.push((key, 1));
        }
    }

    /// Score boost for an entry title: `min(count, 8) * 3`, so a habitually
    /// picked action can climb past neighbouring entries (scores are spaced
    /// a few points apart) but never leapfrog a caret diagnostic (100).
    pub fn boost(&self, title: &str) -> i32 {
        let key = normalize_pick_key(title);
        let count = self
            .counts
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, c)| *c)
            .unwrap_or(0);
        (count.min(8) * 3) as i32
    }

    /// (normalised key, count) pairs for persistence, first-recorded order.
    pub fn pairs(&self) -> Vec<(String, u32)> {
        self.counts.clone()
    }

    /// Rebuild from persisted pairs. Keys are re-normalised (so raw titles
    /// also work), duplicates merge, zero counts and empty keys are dropped.
    pub fn from_pairs<I: IntoIterator<Item = (String, u32)>>(pairs: I) -> Self {
        let mut history = PickHistory::default();
        for (title, count) in pairs {
            if count == 0 {
                continue;
            }
            let key = normalize_pick_key(&title);
            if key.is_empty() {
                continue;
            }
            if let Some((_, existing)) = history.counts.iter_mut().find(|(k, _)| *k == key) {
                *existing = existing.saturating_add(count);
            } else {
                history.counts.push((key, count));
            }
        }
        history
    }

    pub fn clear(&mut self) {
        self.counts.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.counts.is_empty()
    }
}

/// UE-221: bounded, secret-redacted excerpt of a terminal tail for a prompt.
/// Keeps at most the last 30 lines and `PROMPT_EXCERPT_CHARS` chars; any line
/// mentioning password/token/secret/api_key (case-insensitive) is replaced
/// wholesale so credentials echoed in a terminal never reach the agent.
fn terminal_excerpt(tail: &str) -> String {
    const SECRET_MARKERS: [&str; 4] = ["password", "token", "secret", "api_key"];
    let lines: Vec<&str> = tail.lines().collect();
    let start = lines.len().saturating_sub(30);
    let redacted: Vec<String> = lines[start..]
        .iter()
        .map(|line| {
            let lower = line.to_ascii_lowercase();
            if SECRET_MARKERS.iter().any(|m| lower.contains(m)) {
                "[redacted line: looked like a secret]".to_string()
            } else {
                line.to_string()
            }
        })
        .collect();
    excerpt(&redacted.join("\n"), PROMPT_EXCERPT_CHARS)
}

/// UE-221: the most recent error-ish line in a terminal tail, if any.
fn last_terminal_error(tail: &str) -> Option<String> {
    const ERROR_MARKERS: [&str; 4] = ["panic", "error", "failed", "exit"];
    tail.lines()
        .rev()
        .find(|line| {
            let lower = line.to_ascii_lowercase();
            ERROR_MARKERS.iter().any(|m| lower.contains(m))
        })
        .map(|line| first_line(line, 90))
}

/// Parse model suggestion lines into entries, shared by
/// [`merge_enrichment`] and [`apply_enrichment`] (UE-400).
///
/// One suggestion per line as `title | description`, optionally with a
/// trailing `| risk` token (`read-only` / `edit` / `edit-and-run`);
/// leading bullets/numbering are tolerated. Malformed lines (no `|`,
/// empty title or description) are skipped, as are suggestions whose
/// normalised key is already in `seen` (base titles first, then earlier
/// suggestions — `seen` grows as entries are accepted). Each entry's
/// requested risk is gated down to `max_risk` via [`Risk::capped_at`]
/// and its prompt carries the matching guardrail, so a model can
/// suggest but never arm more authority than the caller granted.
fn parse_model_entries(
    model_lines: &str,
    seen: &mut Vec<String>,
    max_risk: Risk,
) -> Vec<InventedEntry> {
    let mut model: Vec<InventedEntry> = Vec::new();
    for raw in model_lines.lines() {
        let mut line = raw.trim();
        // Tolerate bullets ("- ", "* ", "• ") and numbering ("1. ", "2) ").
        for bullet in ["- ", "* ", "• "] {
            if let Some(rest) = line.strip_prefix(bullet) {
                line = rest.trim_start();
                break;
            }
        }
        let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 {
            let rest = &line[digits..];
            if let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
                line = rest.trim_start();
            }
        }
        let Some((title, rest)) = line.split_once('|') else {
            continue;
        };
        // Optional trailing risk token; anything else stays description.
        let (description, requested) = match rest.rsplit_once('|') {
            Some((desc, token)) => match Risk::from_token(token) {
                Some(risk) => (desc, risk),
                None => (rest, Risk::ReadOnly),
            },
            None => (rest, Risk::ReadOnly),
        };
        let title = title.trim().strip_prefix("✦ AI: ").unwrap_or(title.trim());
        let description = description.trim();
        if title.is_empty() || description.is_empty() {
            continue;
        }
        let key = normalize_pick_key(title);
        if key.is_empty() || seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let title = first_line(title, 90);
        let description = first_line(description, 120);
        let risk = requested.capped_at(max_risk);
        model.push(InventedEntry {
            prompt: format!(
                "Carry out this suggested action: {title}. {description}\n\n{}",
                risk.guardrail()
            ),
            title: format!("✦ AI: {title}"),
            description,
            category: "Invent",
            risk,
        });
    }
    model
}

/// Interleave model entries into `base`: the top base entries (up to 3)
/// keep their places, then model and remaining base entries alternate,
/// capped at `cap` (already clamped by the caller; 0 yields nothing).
fn interleave_enrichment(
    base: Vec<InventedEntry>,
    model: Vec<InventedEntry>,
    cap: usize,
) -> Vec<InventedEntry> {
    let mut out: Vec<InventedEntry> = Vec::new();
    let mut base_iter = base.into_iter();
    // The strongest local entries keep their places; enrichment follows.
    for entry in base_iter.by_ref().take(3) {
        if out.len() >= cap {
            return out;
        }
        out.push(entry);
    }
    let mut model_iter = model.into_iter();
    loop {
        let mut progressed = false;
        if let Some(entry) = model_iter.next() {
            progressed = true;
            if out.len() < cap {
                out.push(entry);
            }
        }
        if let Some(entry) = base_iter.next() {
            progressed = true;
            if out.len() < cap {
                out.push(entry);
            }
        }
        if !progressed || out.len() >= cap {
            break;
        }
    }
    out
}

/// UE-228: merge model-suggested entries into the locally generated `base`.
///
/// `model_lines` is the raw text a model streamed back, one suggestion per
/// line as `title | description` (leading bullets/numbering tolerated).
/// Malformed lines (no `|`, empty title or description) are skipped, as are
/// suggestions duplicating a base title (compared by normalised key, so
/// symbol/count differences still dedupe) or an earlier suggestion. Model
/// entries are `ReadOnly` with the matching prompt guardrail — a model can
/// suggest, never arm an edit. The top base entries (up to 3) stay first,
/// then model and remaining base entries interleave, capped at `cap`
/// (clamped to `MAX_ENTRIES`; 0 yields nothing).
///
/// This is the synchronous merge; the live asynchronous path is
/// [`enrichment_request`] + [`apply_enrichment`] (UE-400), which adds
/// stale-context rejection and caller-granted risk gating.
pub fn merge_enrichment(
    base: Vec<InventedEntry>,
    model_lines: &str,
    cap: usize,
) -> Vec<InventedEntry> {
    let cap = cap.min(MAX_ENTRIES);
    if cap == 0 {
        return Vec::new();
    }
    let mut seen: Vec<String> = base.iter().map(|e| normalize_pick_key(&e.title)).collect();
    let model = parse_model_entries(model_lines, &mut seen, Risk::ReadOnly);
    interleave_enrichment(base, model, cap)
}

/// UE-400: deterministic fingerprint of everything in a [`MenuContext`]
/// that shapes the invented menu (FNV-1a over each field, length- and
/// separator-delimited so field boundaries cannot alias). Stable across
/// runs and surfaces; any context change that would alter the menu —
/// caret moved, symbol changed, diagnostics shifted — changes it.
pub fn context_fingerprint(ctx: &MenuContext) -> u64 {
    fn mix(hash: &mut u64, bytes: &[u8]) {
        for &byte in bytes {
            *hash ^= u64::from(byte);
            *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        // Field separator so ("ab", "c") and ("a", "bc") differ.
        *hash ^= 0xff;
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    fn mix_str(hash: &mut u64, text: &str) {
        mix(hash, &(text.len() as u64).to_le_bytes());
        mix(hash, text.as_bytes());
    }
    fn mix_usize(hash: &mut u64, value: usize) {
        mix(hash, &(value as u64).to_le_bytes());
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    mix(&mut hash, &[ctx.origin as u8]);
    mix_str(&mut hash, &ctx.file_name);
    mix_str(&mut hash, &ctx.rel_path);
    mix_str(&mut hash, &ctx.language);
    match &ctx.symbol {
        Some((name, kind)) => {
            mix(&mut hash, &[1]);
            mix_str(&mut hash, name);
            mix_str(&mut hash, kind);
        }
        None => mix(&mut hash, &[0]),
    }
    mix_str(&mut hash, &ctx.selection);
    mix_usize(&mut hash, ctx.caret_line);
    mix_str(&mut hash, &ctx.caret_line_text);
    mix_usize(&mut hash, ctx.diagnostics.len());
    for diag in &ctx.diagnostics {
        mix_usize(&mut hash, diag.line);
        mix(&mut hash, &[diag.severity]);
        mix_str(&mut hash, &diag.message);
        mix_str(&mut hash, &diag.source);
    }
    match &ctx.git_branch {
        Some(branch) => {
            mix(&mut hash, &[1]);
            mix_str(&mut hash, branch);
        }
        None => mix(&mut hash, &[0]),
    }
    mix(&mut hash, &[u8::from(ctx.dirty)]);
    match &ctx.query {
        Some(query) => {
            mix(&mut hash, &[1]);
            mix_str(&mut hash, query);
        }
        None => mix(&mut hash, &[0]),
    }
    mix_str(&mut hash, &ctx.terminal_tail);
    mix_str(&mut hash, &ctx.terminal_title);
    mix_usize(&mut hash, ctx.changed_files);
    mix_usize(&mut hash, ctx.dirty_buffers);
    mix_str(&mut hash, &ctx.agent_state);
    mix_usize(&mut hash, ctx.agent_entries);
    mix_usize(&mut hash, ctx.box_lines);
    mix_str(&mut hash, &ctx.find_query);
    mix_usize(&mut hash, ctx.find_matches);
    hash
}

/// UE-400: one asynchronous model-enrichment round for an open menu.
///
/// Built by [`enrichment_request`] at menu-open time; the caller sends
/// `prompt` through the existing agent/provider path (never blocking
/// menu open) and hands the streamed text to [`apply_enrichment`] with
/// the then-current context. `fingerprint` pins the request to the
/// context it was built from; `cap` is the total menu size and
/// `max_model_entries` the most of it the model may fill; `max_risk`
/// is the authority ceiling for model-suggested entries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnrichmentRequest {
    pub fingerprint: u64,
    pub prompt: String,
    pub cap: usize,
    pub max_model_entries: usize,
    pub max_risk: Risk,
}

fn origin_label(origin: MenuOrigin) -> &'static str {
    match origin {
        MenuOrigin::Editor => "editor",
        MenuOrigin::Palette => "command palette",
        MenuOrigin::Explorer => "file explorer",
        MenuOrigin::Tab => "editor tab",
        MenuOrigin::Search => "search results",
        MenuOrigin::Terminal => "terminal",
        MenuOrigin::Problems => "problems panel",
        MenuOrigin::Git => "source control",
        MenuOrigin::Agent => "agent panel",
    }
}

/// UE-400: build the enrichment request for `ctx` and its locally
/// generated `base` menu, or `None` when enrichment is off (`cap` 0).
///
/// `cap` is the caller's configured menu size, narrowed by
/// [`origin_cap`] for this origin; the model may fill at most half the
/// menu (rounded up), so local entries always keep the majority.
/// `max_risk` is the caller's authority ceiling for model entries —
/// pass `Risk::ReadOnly` unless the user opted into model-armed edits.
/// The prompt is bounded and self-contained: context summary, the base
/// titles not to duplicate, and the exact line format
/// [`apply_enrichment`] parses. Terminal output goes through the same
/// secret redaction as local entries.
pub fn enrichment_request(
    ctx: &MenuContext,
    base: &[InventedEntry],
    cap: usize,
    max_risk: Risk,
) -> Option<EnrichmentRequest> {
    let cap = origin_cap(ctx.origin, cap);
    if cap == 0 {
        return None;
    }
    let max_model_entries = cap.div_ceil(2).max(1);
    let mut prompt = format!(
        "You invent extra actions for an editor menu opened from the {}.          Suggest at most {max_model_entries} additional actions tailored to          the context below — specific to this file, symbol, and moment, not          generic editor commands. One suggestion per line, exactly:\n\
         title | one-line description | risk\n\
         where risk is one of read-only, edit, edit-and-run. Titles are          short imperative phrases naming the actual code involved. Do not          repeat or rephrase any existing entry listed below. Output only          the suggestion lines, no preamble.\n\nContext: {}",
        origin_label(ctx.origin),
        ctx.whereabouts(),
    );
    if !ctx.language.is_empty() {
        prompt.push_str(&format!(" ({})", ctx.language));
    }
    if let Some((symbol, kind)) = &ctx.symbol {
        prompt.push_str(&format!(", symbol `{symbol}` ({kind})"));
    }
    if let Some(branch) = &ctx.git_branch {
        prompt.push_str(&format!(
            ", git branch `{branch}`, {} changed file(s)",
            ctx.changed_files
        ));
    }
    if ctx.dirty {
        prompt.push_str(", unsaved changes");
    }
    prompt.push('.');
    if !ctx.diagnostics.is_empty() {
        prompt.push_str("\nDiagnostics:");
        for diag in ctx.diagnostics.iter().take(6) {
            prompt.push_str(&format!(
                "\n- line {} (severity {}): {}",
                diag.line + 1,
                diag.severity,
                first_line(&diag.message, 120)
            ));
        }
    }
    if !ctx.selection.trim().is_empty() {
        prompt.push_str(&format!(
            "\n\nSelected code:\n```\n{}\n```",
            excerpt(ctx.selection.trim(), 600)
        ));
    } else if !ctx.caret_line_text.trim().is_empty() {
        prompt.push_str(&format!(
            "\n\nCaret line:\n```\n{}\n```",
            first_line(&ctx.caret_line_text, 300)
        ));
    }
    if ctx.origin == MenuOrigin::Terminal && !ctx.terminal_tail.trim().is_empty() {
        prompt.push_str(&format!(
            "\n\nRecent terminal output:\n```\n{}\n```",
            terminal_excerpt(&ctx.terminal_tail)
        ));
    }
    if !base.is_empty() {
        prompt.push_str("\n\nExisting entries (do not duplicate):");
        for entry in base {
            prompt.push_str(&format!("\n- {}", entry.title));
        }
    }
    Some(EnrichmentRequest {
        fingerprint: context_fingerprint(ctx),
        prompt,
        cap,
        max_model_entries,
        max_risk,
    })
}

/// UE-400: apply an asynchronous enrichment result to the open menu.
///
/// `current` is the context as it stands when the model answered. If
/// its [`context_fingerprint`] no longer matches the request's — caret
/// moved, file switched, diagnostics shifted — the model text is
/// discarded wholesale and `base` returns capped at the request cap:
/// stale suggestions for a context the user already left never surface.
/// On a match, model entries are parsed with dedupe against `base` and
/// each other, risk-gated to the request's `max_risk`, truncated to
/// `max_model_entries`, and interleaved under the total `cap` exactly
/// as [`merge_enrichment`] does.
pub fn apply_enrichment(
    current: &MenuContext,
    base: Vec<InventedEntry>,
    request: &EnrichmentRequest,
    model_lines: &str,
) -> Vec<InventedEntry> {
    let cap = request.cap.min(MAX_ENTRIES);
    if context_fingerprint(current) != request.fingerprint {
        let mut base = base;
        base.truncate(cap);
        return base;
    }
    if cap == 0 {
        return Vec::new();
    }
    let mut seen: Vec<String> = base.iter().map(|e| normalize_pick_key(&e.title)).collect();
    let mut model = parse_model_entries(model_lines, &mut seen, request.max_risk);
    model.truncate(request.max_model_entries);
    interleave_enrichment(base, model, cap)
}

/// UE-205/223/228 (round 40): identity of one open menu instance.
///
/// The fingerprint alone cannot tell two successive opens of the same
/// context apart (menu closed, reopened at the same caret), so the
/// caller bumps `generation` on every open/close and hands the token to
/// the enrichment stream; chunks addressed to an older generation are
/// dropped even when the context fingerprint still matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MenuToken {
    pub generation: u64,
    pub fingerprint: u64,
}

impl MenuToken {
    pub fn new(generation: u64, ctx: &MenuContext) -> Self {
        MenuToken {
            generation,
            fingerprint: context_fingerprint(ctx),
        }
    }

    /// True while `current` is still the context this token was minted
    /// for and `live_generation` is still the open menu's generation.
    pub fn is_live(&self, live_generation: u64, current: &MenuContext) -> bool {
        self.generation == live_generation && self.fingerprint == context_fingerprint(current)
    }
}

/// UE-228 (round 40): incremental, line-fed enrichment for an open menu.
///
/// [`apply_enrichment`] merges a complete model reply at once; a model
/// that *streams* needs the same merge applied as lines arrive, without
/// re-parsing or duplicating what already landed. This stream owns that
/// state: feed raw chunks (any split point, including mid-line) with
/// [`EnrichmentStream::feed_chunk`], repaint from the returned menu when
/// it is `Some`, and call [`EnrichmentStream::finish`] at end-of-stream
/// to flush a final unterminated line.
///
/// Staleness is checked on every feed against both the [`MenuToken`]
/// generation and the live context fingerprint: once stale (or
/// [`EnrichmentStream::invalidate`]d on menu close) the stream is dead
/// permanently — late chunks return `None` and are counted in
/// [`EnrichmentStream::dropped_chunks`], never resurrecting entries for
/// a menu the user already left. Dedupe state persists across chunks,
/// the model-entry cap and risk ceiling from the request hold for the
/// whole stream, and an over-long unterminated line is discarded rather
/// than buffered without bound.
#[derive(Clone, Debug)]
pub struct EnrichmentStream {
    token: MenuToken,
    request: EnrichmentRequest,
    base: Vec<InventedEntry>,
    seen: Vec<String>,
    model: Vec<InventedEntry>,
    partial: String,
    dead: bool,
    dropped_chunks: usize,
    discarded_lines: usize,
}

/// Ceiling for one buffered partial model line; longer means the model
/// is not speaking the suggestion format and the line is dropped.
const MAX_STREAM_LINE_BYTES: usize = 8 * 1024;

impl EnrichmentStream {
    /// Start streaming enrichment for the menu identified by `token`
    /// (minted from the same context as `request`) over its locally
    /// generated `base` entries.
    pub fn new(token: MenuToken, request: EnrichmentRequest, base: Vec<InventedEntry>) -> Self {
        let seen = base.iter().map(|e| normalize_pick_key(&e.title)).collect();
        EnrichmentStream {
            token,
            request,
            base,
            seen,
            model: Vec::new(),
            partial: String::new(),
            dead: false,
            dropped_chunks: 0,
            discarded_lines: 0,
        }
    }

    pub fn token(&self) -> MenuToken {
        self.token
    }

    /// Model entries accepted so far (before interleave/cap).
    pub fn accepted(&self) -> usize {
        self.model.len()
    }

    /// Chunks dropped because the menu closed or the context moved.
    pub fn dropped_chunks(&self) -> usize {
        self.dropped_chunks
    }

    /// Complete lines discarded as malformed, duplicate, over the model
    /// cap, or over-long. (Duplicates/malformed are counted by the
    /// parser's silence: lines fed minus lines accepted or buffered.)
    pub fn discarded_lines(&self) -> usize {
        self.discarded_lines
    }

    pub fn is_dead(&self) -> bool {
        self.dead
    }

    /// Menu closed (or superseded): every later chunk is dropped.
    pub fn invalidate(&mut self) {
        self.dead = true;
        self.partial.clear();
    }

    fn live(&mut self, live_generation: u64, current: &MenuContext) -> bool {
        if self.dead {
            return false;
        }
        if !self.token.is_live(live_generation, current)
            || self.token.fingerprint != self.request.fingerprint
        {
            // Context moved or a newer menu replaced this one: die
            // permanently so a later chunk that happens to match again
            // (caret moved back) cannot resurrect stale suggestions.
            self.invalidate();
            return false;
        }
        true
    }

    fn menu(&self) -> Vec<InventedEntry> {
        let cap = self.request.cap.min(MAX_ENTRIES);
        interleave_enrichment(self.base.clone(), self.model.clone(), cap)
    }

    fn accept_lines(&mut self, text: &str) {
        if self.model.len() >= self.request.max_model_entries {
            self.discarded_lines += text.lines().filter(|l| !l.trim().is_empty()).count();
            return;
        }
        let before = self.model.len();
        let mut parsed = parse_model_entries(text, &mut self.seen, self.request.max_risk);
        let room = self.request.max_model_entries - self.model.len();
        if parsed.len() > room {
            self.discarded_lines += parsed.len() - room;
            parsed.truncate(room);
        }
        self.model.extend(parsed);
        let fed = text.lines().filter(|l| !l.trim().is_empty()).count();
        self.discarded_lines += fed.saturating_sub(self.model.len() - before);
    }

    /// Feed one streamed chunk. Returns the repaint-ready merged menu
    /// when the chunk completed at least one line (even a discarded
    /// one, so the caller can clear a "thinking" affordance), `None`
    /// when nothing completed yet or the chunk was dropped as stale.
    pub fn feed_chunk(
        &mut self,
        live_generation: u64,
        current: &MenuContext,
        chunk: &str,
    ) -> Option<Vec<InventedEntry>> {
        if !self.live(live_generation, current) {
            self.dropped_chunks += 1;
            return None;
        }
        self.partial.push_str(chunk);
        let Some(last_newline) = self.partial.rfind('\n') else {
            if self.partial.len() > MAX_STREAM_LINE_BYTES {
                self.partial.clear();
                self.discarded_lines += 1;
                return Some(self.menu());
            }
            return None;
        };
        let complete: String = self.partial.drain(..=last_newline).collect();
        if self.partial.len() > MAX_STREAM_LINE_BYTES {
            self.partial.clear();
            self.discarded_lines += 1;
        }
        self.accept_lines(&complete);
        Some(self.menu())
    }

    /// End of stream: flush a final unterminated line and return the
    /// final menu, or `None` if the stream is stale/dead.
    pub fn finish(
        &mut self,
        live_generation: u64,
        current: &MenuContext,
    ) -> Option<Vec<InventedEntry>> {
        if !self.live(live_generation, current) {
            self.dropped_chunks += 1;
            return None;
        }
        let rest = std::mem::take(&mut self.partial);
        if !rest.trim().is_empty() {
            self.accept_lines(&rest);
        }
        Some(self.menu())
    }
}

/// Invent entries for `ctx`, best first, at most `cap` of them.
/// Pure and allocation-light: safe to call on every menu open.
pub fn generate(ctx: &MenuContext, cap: usize) -> Vec<InventedEntry> {
    generate_ranked(ctx, cap, &PickHistory::default())
}

/// UE-226: like [`generate`], but each entry's score is boosted by how often
/// the user has picked that action before (see [`PickHistory::boost`]).
pub fn generate_ranked(ctx: &MenuContext, cap: usize, history: &PickHistory) -> Vec<InventedEntry> {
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
    // Multi-line completion at the caret (ghost text, accept by
    // line/block/word; deterministic + FIM model sources).
    if !has_selection {
        push(
            88,
            ctx.entry(
                format!("predict the next block in {file} at line {}", ctx.caret_line + 1),
                "Multi-line ghost completion here (Alt+\\, Tab accepts)".to_string(),
                &format!(
                    "Predict the next block of code at {} line {} as a multi-line completion, grounded in identifiers that already exist in this workspace. Show it as ghost text for line/block/word acceptance; do not apply it directly.",
                    ctx.rel_path,
                    ctx.caret_line + 1
                ),
                "Complete",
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
        MenuOrigin::Terminal => {
            let pane = if ctx.terminal_title.trim().is_empty() {
                "this terminal".to_string()
            } else {
                format!("`{}`", first_line(&ctx.terminal_title, 40))
            };
            let tail = terminal_excerpt(&ctx.terminal_tail);
            let tail_block = if tail.trim().is_empty() {
                "No terminal output was captured.".to_string()
            } else {
                format!("Recent terminal output:\n```\n{tail}\n```")
            };
            if let Some(error_line) = last_terminal_error(&ctx.terminal_tail) {
                push(
                    96,
                    ctx.entry(
                        format!("explain the last error in {pane}"),
                        first_line(&error_line, 90),
                        &format!(
                            "Explain the last error in the terminal {pane}: \
                             `{error_line}`. Say what failed, the likely cause, \
                             and what to check first.\n\n{tail_block}"
                        ),
                        "Explain",
                        Risk::ReadOnly,
                    ),
                );
                push(
                    90,
                    ctx.entry(
                        format!("suggest a fix command for the failure in {pane}"),
                        "The exact command to try next, and why".to_string(),
                        &format!(
                            "Based on the failure in the terminal {pane} \
                             (`{error_line}`), suggest the exact command(s) to \
                             fix it or diagnose it further, in order, with a \
                             one-line why for each. Do not run anything \
                             yourself.\n\n{tail_block}"
                        ),
                        "Fix",
                        Risk::ReadOnly,
                    ),
                );
            } else {
                push(
                    88,
                    ctx.entry(
                        format!("explain the last output in {pane}"),
                        "What the last command produced and whether it worked".to_string(),
                        &format!(
                            "Explain the last output in the terminal {pane}: \
                             what ran, what it produced, and whether it \
                             succeeded.\n\n{tail_block}"
                        ),
                        "Explain",
                        Risk::ReadOnly,
                    ),
                );
                push(
                    84,
                    ctx.entry(
                        format!("suggest the next command in {pane}"),
                        "A sensible follow-up to the last output".to_string(),
                        &format!(
                            "Based on the recent output in the terminal {pane}, \
                             suggest the most useful next command and why. Do \
                             not run anything yourself.\n\n{tail_block}"
                        ),
                        "Invent",
                        Risk::ReadOnly,
                    ),
                );
            }
            push(
                82,
                ctx.entry(
                    format!("summarise this terminal session in {pane}"),
                    "What ran, what changed, what is still open".to_string(),
                    &format!(
                        "Summarise the terminal session in {pane}: what ran, \
                         what succeeded or failed, and anything left \
                         unfinished.\n\n{tail_block}"
                    ),
                    "Explain",
                    Risk::ReadOnly,
                ),
            );
        }
        MenuOrigin::Problems => {
            let total = ctx.diagnostics.len();
            if errors.is_empty() && warnings == 0 {
                push(
                    88,
                    ctx.entry(
                        "explain why there are no problems right now".to_string(),
                        "What is being checked, and what is not".to_string(),
                        &format!(
                            "There are currently no error or warning diagnostics \
                             for {}. Explain what is being checked and which \
                             classes of problem would not show up here.",
                            ctx.rel_path
                        ),
                        "Explain",
                        Risk::ReadOnly,
                    ),
                );
            }
            if !errors.is_empty() {
                // Group errors by source for the prompt, largest group first.
                let mut groups: Vec<(String, usize)> = Vec::new();
                for d in &errors {
                    let source = if d.source.is_empty() {
                        "unsourced".to_string()
                    } else {
                        d.source.clone()
                    };
                    if let Some((_, n)) = groups.iter_mut().find(|(s, _)| *s == source) {
                        *n += 1;
                    } else {
                        groups.push((source, 1));
                    }
                }
                groups.sort_by(|a, b| b.1.cmp(&a.1));
                let grouped = groups
                    .iter()
                    .map(|(source, n)| format!("- {source}: {n} error(s)"))
                    .collect::<Vec<_>>()
                    .join("\n");
                push(
                    97,
                    ctx.entry(
                        format!("fix all {} errors, grouped by source", errors.len()),
                        format!("{total} problem(s) in {file}, errors first"),
                        &format!(
                            "Fix all {} error diagnostics in {}, grouped by \
                             source (largest group first):\n{grouped}\n\n{}",
                            errors.len(),
                            ctx.rel_path,
                            errors
                                .iter()
                                .take(12)
                                .map(|d| format!(
                                    "- line {}: {}",
                                    d.line + 1,
                                    first_line(&d.message, 160)
                                ))
                                .collect::<Vec<_>>()
                                .join("\n")
                        ),
                        "Fix",
                        Risk::EditAndRun,
                    ),
                );
            }
            if let Some(d) = ctx.diagnostics.iter().min_by_key(|d| d.severity) {
                let what = match d.severity {
                    1 => "error",
                    2 => "warning",
                    _ => "diagnostic",
                };
                push(
                    93,
                    ctx.entry(
                        format!("explain the most severe problem (line {})", d.line + 1),
                        first_line(&d.message, 90),
                        &format!(
                            "Explain the most severe problem in {} — the {what} \
                             at line {}: {}{}. Say what triggered it and the \
                             usual fixes.",
                            ctx.rel_path,
                            d.line + 1,
                            d.message,
                            if d.source.is_empty() {
                                String::new()
                            } else {
                                format!(" [{}]", d.source)
                            }
                        ),
                        "Explain",
                        Risk::ReadOnly,
                    ),
                );
            }
            if warnings > 0 {
                push(
                    86,
                    ctx.entry(
                        format!("triage the {warnings} warning(s) in {file}"),
                        "Which warnings matter, which are noise".to_string(),
                        &format!(
                            "Triage the {warnings} warning diagnostics in {}: \
                             which indicate real defects, which are style/noise, \
                             and the order you would fix them in. Do not fix \
                             anything yet.",
                            ctx.rel_path
                        ),
                        "Review",
                        Risk::ReadOnly,
                    ),
                );
            }
        }
        MenuOrigin::Git => {
            let branch_note = match &ctx.git_branch {
                Some(branch) => format!(" on branch `{branch}`"),
                None => String::new(),
            };
            let dirty_note = if ctx.dirty_buffers > 0 {
                format!(", {} unsaved buffer(s)", ctx.dirty_buffers)
            } else {
                String::new()
            };
            push(
                90,
                ctx.entry(
                    if ctx.changed_files > 0 {
                        format!(
                            "review the {} changed file(s){branch_note}",
                            ctx.changed_files
                        )
                    } else {
                        format!("review the working tree{branch_note}")
                    },
                    format!("A defect hunt across the current changes{dirty_note}"),
                    &format!(
                        "Review the current working-tree changes{branch_note} \
                         ({} changed file(s){dirty_note}) adversarially for \
                         concrete bugs and failure modes, worst first, citing \
                         files and lines.",
                        ctx.changed_files
                    ),
                    "Review",
                    Risk::ReadOnly,
                ),
            );
            push(
                86,
                ctx.entry(
                    format!(
                        "draft a commit message from the {} changed file(s)",
                        ctx.changed_files
                    ),
                    "From the current diff, in the repo's style".to_string(),
                    &format!(
                        "Draft a commit message for the current changes{branch_note} \
                         ({} changed file(s){dirty_note}), matching this repo's \
                         commit style. Do not commit anything.",
                        ctx.changed_files
                    ),
                    "Document",
                    Risk::ReadOnly,
                ),
            );
            push(
                80,
                ctx.entry(
                    format!(
                        "find risky changes among the {} changed file(s)",
                        ctx.changed_files
                    ),
                    "Secrets, debug leftovers, accidental edits".to_string(),
                    &format!(
                        "Inspect the current changes{branch_note} for risky \
                         content: committed secrets, debug leftovers, generated \
                         files, unrelated edits, and anything that looks \
                         accidental. List each with its file.",
                    ),
                    "Review",
                    Risk::ReadOnly,
                ),
            );
            if ctx.dirty_buffers > 0 {
                push(
                    76,
                    ctx.entry(
                        format!(
                            "check the {} unsaved buffer(s) before committing",
                            ctx.dirty_buffers
                        ),
                        "Unsaved work a commit would miss".to_string(),
                        &format!(
                            "I have {} buffer(s) with unsaved changes{branch_note}. \
                             Explain what a commit right now would miss and \
                             sanity-check the unsaved edits for mistakes.",
                            ctx.dirty_buffers
                        ),
                        "Review",
                        Risk::ReadOnly,
                    ),
                );
            }
        }
        MenuOrigin::Agent => {
            let state = if ctx.agent_state.trim().is_empty() {
                "unknown state".to_string()
            } else {
                first_line(&ctx.agent_state, 40)
            };
            push(
                88,
                ctx.entry(
                    format!(
                        "summarise the agent conversation so far ({} entries, {state})",
                        ctx.agent_entries
                    ),
                    "Decisions made, work done, threads left open".to_string(),
                    &format!(
                        "Summarise our agent conversation so far ({} entries, \
                         currently {state}): decisions made, work completed, \
                         and anything left open or undecided.",
                        ctx.agent_entries
                    ),
                    "Explain",
                    Risk::ReadOnly,
                ),
            );
            push(
                84,
                ctx.entry(
                    format!("suggest next steps from here ({state})"),
                    "The most useful follow-ups, in order".to_string(),
                    &format!(
                        "Given the agent conversation so far ({} entries, \
                         currently {state}), suggest the most useful next \
                         steps in order, each with a one-line why. Do not \
                         carry any of them out yet.",
                        ctx.agent_entries
                    ),
                    "Invent",
                    Risk::ReadOnly,
                ),
            );
            push(
                78,
                ctx.entry(
                    "critique the last agent answer/plan".to_string(),
                    "Gaps, wrong assumptions, unverified claims".to_string(),
                    "Critique your last answer/plan in this conversation: \
                     gaps, wrong assumptions, and claims that were not \
                     verified. Be specific and do not redo the work yet.",
                    "Review",
                    Risk::ReadOnly,
                ),
            );
        }
    }

    // ---- UE-227: box/multi-cursor and find-match entries (any origin) ----
    if ctx.box_lines >= 2 {
        push(
            76,
            ctx.entry(
                format!("edit all {} box-selected lines at once", ctx.box_lines),
                "One consistent change across every line in the box".to_string(),
                &format!(
                    "I have a box/multi-cursor selection spanning {} lines in \
                     {}. Apply one consistent edit across all of those lines, \
                     listing each line's change before applying anything.",
                    ctx.box_lines, ctx.rel_path
                ),
                "Refactor",
                Risk::EditAndRun,
            ),
        );
        push(
            71,
            ctx.entry(
                format!(
                    "check consistency across the {} box-selected lines",
                    ctx.box_lines
                ),
                "Naming, alignment and pattern drift between the lines".to_string(),
                &format!(
                    "Check the {} box-selected lines in {} for consistency: \
                     naming, alignment, ordering and any line that breaks \
                     the pattern the others follow.",
                    ctx.box_lines, ctx.rel_path
                ),
                "Review",
                Risk::ReadOnly,
            ),
        );
    }
    if ctx.find_matches >= 2 && !ctx.find_query.trim().is_empty() {
        let q = first_line(&ctx.find_query, 60);
        push(
            75,
            ctx.entry(
                format!("explain all {} matches for `{q}`", ctx.find_matches),
                "What each match is for, and which matter".to_string(),
                &format!(
                    "I searched {} for `{q}` and found {} matches. Explain \
                     what the matches are for, which are load-bearing, and \
                     any that look like leftovers.",
                    ctx.rel_path, ctx.find_matches
                ),
                "Explain",
                Risk::ReadOnly,
            ),
        );
        push(
            70,
            ctx.entry(
                format!(
                    "refactor all {} matches for `{q}` consistently",
                    ctx.find_matches
                ),
                "One consistent change across every match".to_string(),
                &format!(
                    "Look at all {} matches for `{q}` in {} and propose one \
                     consistent refactor across them, listing each site \
                     before changing anything.",
                    ctx.find_matches, ctx.rel_path
                ),
                "Refactor",
                Risk::EditAndRun,
            ),
        );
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
        .map(|(i, (score, entry))| (i, score + history.boost(&entry.title), entry))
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
    fn terminal_origin_explains_error_and_redacts_secrets() {
        let mut c = ctx();
        c.origin = MenuOrigin::Terminal;
        c.terminal_title = "cargo build".into();
        c.terminal_tail =
            "compiling\nAPI_KEY=hunter2\nerror[E0308]: mismatched types\nprocess exit code 101\n"
                .into();
        let entries = generate(&c, 12);
        let titles: Vec<&str> = entries.iter().map(|e| e.title.as_str()).collect();
        assert!(titles.iter().any(|t| t.contains("explain the last error")));
        assert!(titles.iter().any(|t| t.contains("suggest a fix command")));
        assert!(
            titles
                .iter()
                .any(|t| t.contains("summarise this terminal session"))
        );
        for e in &entries {
            assert!(!e.prompt.contains("hunter2"), "{}", e.title);
            assert!(e.prompt.len() < 4_000, "{}", e.title);
        }
        // Clean output: explain last output instead of an error.
        c.terminal_tail = "all 42 tests passed\n".into();
        let titles: Vec<String> = generate(&c, 12).into_iter().map(|e| e.title).collect();
        assert!(titles.iter().any(|t| t.contains("explain the last output")));
    }

    #[test]
    fn problems_origin_groups_errors_and_triages_warnings() {
        let mut c = ctx();
        c.origin = MenuOrigin::Problems;
        c.caret_line = 0;
        c.diagnostics = vec![
            DiagSummary {
                line: 3,
                severity: 1,
                message: "boom".into(),
                source: "rustc".into(),
            },
            DiagSummary {
                line: 5,
                severity: 1,
                message: "bang".into(),
                source: "rustc".into(),
            },
            DiagSummary {
                line: 7,
                severity: 2,
                message: "unused".into(),
                source: "clippy".into(),
            },
        ];
        let entries = generate(&c, 12);
        let titles: Vec<&str> = entries.iter().map(|e| e.title.as_str()).collect();
        assert!(
            titles
                .iter()
                .any(|t| t.contains("fix all 2 errors, grouped by source"))
        );
        assert!(
            titles
                .iter()
                .any(|t| t.contains("explain the most severe problem (line 4)"))
        );
        assert!(titles.iter().any(|t| t.contains("triage the 1 warning(s)")));
        let grouped = entries
            .iter()
            .find(|e| e.title.contains("grouped by source"))
            .unwrap();
        assert!(grouped.prompt.contains("rustc: 2 error(s)"));
    }

    #[test]
    fn git_and_agent_origins_use_their_counts() {
        let mut c = ctx();
        c.origin = MenuOrigin::Git;
        c.changed_files = 7;
        c.dirty_buffers = 2;
        c.git_branch = Some("feature/x".into());
        let titles: Vec<String> = generate(&c, 12).into_iter().map(|e| e.title).collect();
        assert!(
            titles
                .iter()
                .any(|t| t.contains("review the 7 changed file(s)"))
        );
        assert!(
            titles
                .iter()
                .any(|t| t.contains("draft a commit message from the 7"))
        );
        assert!(
            titles
                .iter()
                .any(|t| t.contains("find risky changes among the 7"))
        );
        assert!(titles.iter().any(|t| t.contains("2 unsaved buffer(s)")));

        c.origin = MenuOrigin::Agent;
        c.agent_state = "awaiting approval".into();
        c.agent_entries = 15;
        let titles: Vec<String> = generate(&c, 12).into_iter().map(|e| e.title).collect();
        assert!(
            titles
                .iter()
                .any(|t| t.contains("summarise the agent conversation"))
        );
        assert!(titles.iter().any(|t| t.contains("15 entries")));
        assert!(titles.iter().any(|t| t.contains("suggest next steps")));
        assert!(
            titles
                .iter()
                .any(|t| t.contains("critique the last agent answer"))
        );
    }

    #[test]
    fn origin_caps_shrink_context_menus_only() {
        assert_eq!(origin_cap(MenuOrigin::Editor, 12), 12);
        assert_eq!(origin_cap(MenuOrigin::Palette, 12), 12);
        assert_eq!(origin_cap(MenuOrigin::Terminal, 12), 12);
        assert_eq!(origin_cap(MenuOrigin::Problems, 12), 12);
        assert_eq!(origin_cap(MenuOrigin::Git, 12), 12);
        assert_eq!(origin_cap(MenuOrigin::Agent, 12), 12);
        assert_eq!(origin_cap(MenuOrigin::Explorer, 12), 6);
        assert_eq!(origin_cap(MenuOrigin::Tab, 12), 6);
        assert_eq!(origin_cap(MenuOrigin::Search, 12), 6);
        assert_eq!(origin_cap(MenuOrigin::Explorer, 4), 4);
        assert_eq!(origin_cap(MenuOrigin::Editor, 0), 0);
        assert_eq!(origin_cap(MenuOrigin::Explorer, 0), 0);
        assert_eq!(origin_cap(MenuOrigin::Editor, 999), MAX_ENTRIES);
        assert_eq!(origin_cap(MenuOrigin::Explorer, 999), 6);
    }

    #[test]
    fn pick_history_normalises_and_boosts() {
        let mut history = PickHistory::default();
        assert!(history.is_empty());
        history.record("✦ AI: generate tests for `parse_header`");
        history.record("✦ AI: generate tests for `other_fn`");
        history.record("✦ AI: fix the error at line 42");
        history.record("✦ AI: fix the error at line 7");
        assert_eq!(history.boost("✦ AI: generate tests for `anything`"), 6);
        assert_eq!(history.boost("✦ AI: fix the error at line 99"), 6);
        assert_eq!(history.boost("✦ AI: never picked"), 0);
        // Round-trip through pairs, merging duplicates.
        let restored = PickHistory::from_pairs(
            history
                .pairs()
                .into_iter()
                .chain([("generate tests for `x`".to_string(), 1)]),
        );
        assert_eq!(restored.boost("✦ AI: generate tests for `y`"), 9);
        // Boost is capped.
        let capped = PickHistory::from_pairs([("explain `x`".to_string(), 100)]);
        assert_eq!(capped.boost("✦ AI: explain `z`"), 24);
        let mut cleared = capped;
        cleared.clear();
        assert!(cleared.is_empty());
        assert_eq!(cleared.boost("✦ AI: explain `z`"), 0);
    }

    #[test]
    fn generate_ranked_lifts_frequently_picked_actions() {
        let mut c = ctx();
        c.symbol = Some(("parse_header".into(), "function".into()));
        let plain = generate(&c, 12);
        let mut history = PickHistory::default();
        for _ in 0..8 {
            history.record("✦ AI: document `whatever`");
        }
        let ranked = generate_ranked(&c, 12, &history);
        let pos = |entries: &[InventedEntry]| {
            entries
                .iter()
                .position(|e| e.title.contains("document `"))
                .unwrap()
        };
        assert!(
            pos(&ranked) < pos(&plain),
            "boost should lift the picked action"
        );
        // Empty history ranks exactly like generate().
        assert_eq!(generate_ranked(&c, 12, &PickHistory::default()), plain);
    }

    #[test]
    fn box_and_find_entries_need_their_thresholds() {
        let mut c = ctx();
        c.box_lines = 5;
        c.find_query = "unwrap".into();
        c.find_matches = 9;
        let titles: Vec<String> = generate(&c, 16).into_iter().map(|e| e.title).collect();
        assert!(
            titles
                .iter()
                .any(|t| t.contains("edit all 5 box-selected lines"))
        );
        assert!(
            titles
                .iter()
                .any(|t| t.contains("check consistency across the 5"))
        );
        assert!(
            titles
                .iter()
                .any(|t| t.contains("explain all 9 matches for `unwrap`"))
        );
        assert!(
            titles
                .iter()
                .any(|t| t.contains("refactor all 9 matches for `unwrap`"))
        );
        // Below threshold / empty query: none of them.
        c.box_lines = 1;
        c.find_matches = 1;
        let titles: Vec<String> = generate(&c, 16).into_iter().map(|e| e.title).collect();
        assert!(!titles.iter().any(|t| t.contains("box-selected")));
        assert!(!titles.iter().any(|t| t.contains("matches for")));
    }

    #[test]
    fn merge_enrichment_parses_dedupes_and_interleaves() {
        let mut c = ctx();
        c.symbol = Some(("parse_header".into(), "function".into()));
        let base = generate(&c, 8);
        let base_len = base.len();
        let model = "- profile the hot path | Find where time actually goes\n\
                     2. explain `other_fn` | duplicate of a base entry\n\
                     this line is malformed\n\
                     * | missing title\n\
                     missing description |\n\
                     suggest a benchmark | Measure before optimising\n";
        let merged = merge_enrichment(base, model, 24);
        let titles: Vec<&str> = merged.iter().map(|e| e.title.as_str()).collect();
        assert!(titles.iter().any(|t| t.contains("profile the hot path")));
        assert!(titles.iter().any(|t| t.contains("suggest a benchmark")));
        assert_eq!(merged.len(), base_len + 2);
        // Top-3 base entries stay first; first model entry follows them.
        assert!(merged[3].title.contains("profile the hot path"));
        for e in &merged {
            if e.title.contains("profile") || e.title.contains("benchmark") {
                assert_eq!(e.risk, Risk::ReadOnly);
                assert!(e.prompt.contains("do not edit any file"), "{}", e.title);
            }
        }
        // Cap and zero cap hold.
        assert_eq!(merge_enrichment(generate(&c, 8), model, 4).len(), 4);
        assert!(merge_enrichment(generate(&c, 8), model, 0).is_empty());
    }

    #[test]
    fn enrichment_request_builds_prompt_fingerprint_and_caps() {
        let mut c = ctx();
        c.symbol = Some(("parse_header".into(), "function".into()));
        c.diagnostics.push(DiagSummary {
            line: 41,
            severity: 1,
            message: "mismatched types".into(),
            source: "rustc".into(),
        });
        let base = generate(&c, 8);
        let request = enrichment_request(&c, &base, 8, Risk::ReadOnly).unwrap();
        assert_eq!(request.fingerprint, context_fingerprint(&c));
        assert_eq!(request.cap, 8);
        assert_eq!(request.max_model_entries, 4);
        assert_eq!(request.max_risk, Risk::ReadOnly);
        assert!(request.prompt.contains("src/app.rs"));
        assert!(request.prompt.contains("parse_header"));
        assert!(request.prompt.contains("mismatched types"));
        assert!(
            request
                .prompt
                .contains("title | one-line description | risk")
        );
        // Base titles are listed so the model does not duplicate them.
        assert!(request.prompt.contains(&base[0].title));
        // Context menus narrow the cap; zero cap disables enrichment.
        c.origin = MenuOrigin::Explorer;
        assert_eq!(
            enrichment_request(&c, &base, 12, Risk::ReadOnly)
                .unwrap()
                .cap,
            6
        );
        assert!(enrichment_request(&c, &base, 0, Risk::ReadOnly).is_none());
        // Fingerprint is stable for equal contexts, sensitive to moves.
        let same = ctx();
        assert_eq!(context_fingerprint(&same), context_fingerprint(&ctx()));
        let mut moved = ctx();
        moved.caret_line += 1;
        assert_ne!(context_fingerprint(&moved), context_fingerprint(&ctx()));
    }

    #[test]
    fn apply_enrichment_discards_stale_context() {
        let mut c = ctx();
        c.symbol = Some(("parse_header".into(), "function".into()));
        let base = generate(&c, 8);
        let request = enrichment_request(&c, &base, 8, Risk::Edit).unwrap();
        let model = "profile the hot path | Find where time goes | edit-and-run";
        // Caret moved while the model was thinking: result discarded,
        // local menu returns untouched (capped).
        let mut moved = c.clone();
        moved.caret_line += 5;
        let stale = apply_enrichment(&moved, base.clone(), &request, model);
        assert_eq!(stale, base);
        assert!(!stale.iter().any(|e| e.title.contains("profile")));
        // Same context: the suggestion lands.
        let fresh = apply_enrichment(&c, base, &request, model);
        assert!(
            fresh
                .iter()
                .any(|e| e.title.contains("profile the hot path"))
        );
    }

    #[test]
    fn apply_enrichment_gates_risk_dedupes_and_caps() {
        let mut c = ctx();
        c.symbol = Some(("parse_header".into(), "function".into()));
        let base = generate(&c, 8);
        let model = "rewrite the parser | Bold new parser | edit-and-run\n\
                     explain `other_fn` | duplicate of a base entry | edit\n\
                     rewrite the parser | same suggestion twice | edit\n\
                     add a benchmark | Measure first | read-only\n\
                     audit the unsafe blocks | Check invariants | edit\n\
                     trace the call graph | Who calls what | read-only\n\
                     one suggestion too many | Beyond the model cap | read-only";
        // ReadOnly ceiling: every model entry is gated down, guardrail
        // included, and at most max_model_entries (4) survive. A short
        // base leaves room under the total cap so the model cap is the
        // binding constraint.
        let short_base = base[..3].to_vec();
        let request = enrichment_request(&c, &base, 8, Risk::ReadOnly).unwrap();
        let merged = apply_enrichment(&c, short_base.clone(), &request, model);
        assert_eq!(merged.len(), 7);
        let model_entries: Vec<&InventedEntry> =
            merged.iter().filter(|e| e.category == "Invent").collect();
        assert_eq!(model_entries.len(), 4);
        for entry in &model_entries {
            assert_eq!(entry.risk, Risk::ReadOnly, "{}", entry.title);
            assert!(
                entry.prompt.contains("do not edit any file"),
                "{}",
                entry.title
            );
        }
        assert_eq!(
            merged
                .iter()
                .filter(|e| e.title.contains("rewrite the parser"))
                .count(),
            1,
            "duplicate suggestions dedupe"
        );
        assert!(!merged.iter().any(|e| e.title.contains("too many")));
        // Edit ceiling: edit-and-run is gated down to Edit, not dropped,
        // and its prompt carries the approval guardrail.
        let request = enrichment_request(&c, &base, 8, Risk::Edit).unwrap();
        let merged = apply_enrichment(&c, short_base, &request, model);
        let rewrite = merged
            .iter()
            .find(|e| e.title.contains("rewrite the parser"))
            .unwrap();
        assert_eq!(rewrite.risk, Risk::Edit);
        assert!(rewrite.prompt.contains("approval"), "{}", rewrite.prompt);
    }

    #[test]
    fn enrichment_stream_merges_incrementally_across_chunk_splits() {
        let mut c = ctx();
        c.symbol = Some(("parse_header".into(), "function".into()));
        let base = generate(&c, 8);
        let request = enrichment_request(&c, &base, 8, Risk::ReadOnly).unwrap();
        let token = MenuToken::new(7, &c);
        let mut stream = EnrichmentStream::new(token, request, base[..3].to_vec());
        // Mid-line split: nothing to repaint yet.
        assert!(stream.feed_chunk(7, &c, "profile the hot").is_none());
        let menu = stream
            .feed_chunk(7, &c, " path | Find where time goes | edit-and-run\n")
            .unwrap();
        assert!(
            menu.iter()
                .any(|e| e.title.contains("profile the hot path"))
        );
        let profile = menu.iter().find(|e| e.title.contains("profile")).unwrap();
        // Risk ceiling holds mid-stream, guardrail included.
        assert_eq!(profile.risk, Risk::ReadOnly);
        assert!(profile.prompt.contains("do not edit any file"));
        // Duplicate across chunks dedupes; malformed line discarded.
        let menu = stream
            .feed_chunk(
                7,
                &c,
                "profile the hot path | again | read-only\nnot a suggestion\n",
            )
            .unwrap();
        assert_eq!(
            menu.iter()
                .filter(|e| e.title.contains("profile the hot path"))
                .count(),
            1
        );
        assert_eq!(stream.accepted(), 1);
        assert_eq!(stream.discarded_lines(), 2);
        // Final unterminated line flushes on finish.
        assert!(
            stream
                .feed_chunk(7, &c, "add a benchmark | Measure first")
                .is_none()
        );
        let menu = stream.finish(7, &c).unwrap();
        assert!(menu.iter().any(|e| e.title.contains("add a benchmark")));
        assert_eq!(stream.accepted(), 2);
    }

    #[test]
    fn enrichment_stream_drops_stale_closed_and_superseded_menus() {
        let c = ctx();
        let base = generate(&c, 8);
        let request = enrichment_request(&c, &base, 8, Risk::ReadOnly).unwrap();
        // Context moved: chunk dropped, stream stays dead even if the
        // caret later moves back to the original context.
        let mut stream =
            EnrichmentStream::new(MenuToken::new(1, &c), request.clone(), base.clone());
        let mut moved = c.clone();
        moved.caret_line += 3;
        assert!(
            stream
                .feed_chunk(1, &moved, "late idea | Too late\n")
                .is_none()
        );
        assert!(stream.is_dead());
        assert!(stream.feed_chunk(1, &c, "late idea | Too late\n").is_none());
        assert_eq!(stream.dropped_chunks(), 2);
        assert_eq!(stream.accepted(), 0);
        // Same context, newer menu generation (closed + reopened):
        // the old stream's chunks are addressed to a dead menu.
        let mut stream =
            EnrichmentStream::new(MenuToken::new(1, &c), request.clone(), base.clone());
        assert!(stream.feed_chunk(2, &c, "late idea | Too late\n").is_none());
        assert!(stream.is_dead());
        // Explicit invalidation on close.
        let mut stream = EnrichmentStream::new(MenuToken::new(3, &c), request, base);
        stream.invalidate();
        assert!(stream.finish(3, &c).is_none());
        assert_eq!(stream.dropped_chunks(), 1);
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
