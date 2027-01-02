//! App methods: ai context (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn ai_repo_context_list(&mut self) {
        // UE-362: claims compiled from live git/buffer/diagnostic/
        // memory/contract/transaction state; snapshot deduped by
        // fingerprint; same claims injected into agent prompts.
        let inputs = self.live_orchestration_inputs();
        let mut rows = vec![(
            "🧠 RepoContext — claims with provenance (RP-02)".into(),
            "facts / hypotheses / decisions / evidence, stale-marked".into(),
            String::new(),
        )];
        for line in crate::core::ai_live_r39_agent::repo_context_lines_live(&inputs) {
            rows.push((line.clone(), String::new(), line));
        }
        self.open_list(ListKind::AiResearch, rows);
    }

    pub(in crate::app) fn ai_evidence_portfolio_list(&mut self) {
        // UE-382
        let proof = self.working_tree_proof();
        let mut lines = proof.portfolio_lines();
        lines.push(format!(
            "false-acceptance risk: {:.0}%",
            proof.false_acceptance_risk() * 100.0
        ));
        lines.extend(proof.remediation_plan());
        self.open_ai_lines(
            "🧾 Evidence portfolio — weighted proof, not vibes (RP-03)",
            "remediation ordered by evidence weight",
            lines,
        );
    }

    pub(in crate::app) fn ai_context_branches_list(&mut self) {
        // UE-385
        let branch = self.repo_context.fork_branch("working-tree");
        let conflicts = self.repo_context.branch_conflicts(&branch);
        let mut lines = branch.lines();
        lines.push(format!("merge conflicts vs base: {}", conflicts.len()));
        for c in &conflicts {
            lines.push(format!(
                "  conflict {}: base {:?} vs branch {:?}",
                c.subject, c.base_text, c.branch_text
            ));
        }
        self.open_ai_lines(
            "🌿 RepoContext branches — fork, merge, staleness (RP-02)",
            "base wins conflicts; stale claims never merge",
            lines,
        );
    }

    pub(in crate::app) fn ai_context_compiler_list(&mut self) {
        // UE-404: live inputs (buffers/git/diagnostics/memory/trace/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🗜 Context compiler (RP-02)",
            "budget by information value; provenance on every kept claim",
            crate::core::ai_live_r37_context::context_compiler_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_context_provenance_list(&mut self) {
        // UE-426: live inputs (buffers/git/diagnostics/memory/trace/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧬 Context provenance graph (RP-02)",
            "claims linked to evidence revisions; invalidation cascades",
            crate::core::ai_live_r37_context::context_provenance_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_evidence_bundle_list(&mut self) {
        // UE-441: live inputs (buffers/git/diagnostics/memory/trace/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧾 PatchProof evidence bundle (RP-03)",
            "requirement traceability; generated tests are not an oracle",
            crate::core::ai_live_r37_context::evidence_bundle_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_context_compression_list(&mut self) {
        // UE-442: live inputs (buffers/git/diagnostics/memory/trace/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🗜 Context compression (RP-02)",
            "value-density knapsack, provenance on every kept claim",
            crate::core::ai_live_r37_context::context_compression_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_context_value_audit_list(&mut self) {
        // UE-462: live inputs (buffers/git/diagnostics/memory/trace/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "💎 Context value audit (RP-02)",
            "value per token; unused claims named",
            crate::core::ai_live_r37_context::context_value_audit_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_context_citations_list(&mut self) {
        // UE-482: live inputs (buffers/git/diagnostics/memory/trace/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔖 Context citation tracker (RP-02)",
            "uncited and stale claims named with reclaimable tokens",
            crate::core::ai_live_r37_context::context_citations_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_turn_outcome_recorder_list(&mut self) {
        // UE-483: live inputs (buffers/git/diagnostics/memory/trace/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🏁 Turn outcome recorder (RP-01)",
            "cost per accepted artifact by autonomy strategy",
            crate::core::ai_live_r37_context::turn_outcome_recorder_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_context_staleness_list(&mut self) {
        // UE-502: live inputs (buffers/git/diagnostics/memory/trace/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🕰 Context staleness invalidation (RP-02)",
            "moved revisions invalidate claims and their dependents",
            crate::core::ai_live_r37_context::context_staleness_lines_live(&inputs),
        );
    }

    // ---- UE round 27: AI improvements only (UE-521..UE-540) ----
    pub(in crate::app) fn ai_turn_outcome_feed_list(&mut self) {
        // UE-521: live inputs (buffers/git/diagnostics/memory/trace/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "📡 Turn-outcome feed audit (RP-05)",
            "agent-loop outcomes ingested, gaps and stalls named",
            crate::core::ai_live_r37_context::turn_outcome_feed_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_architecture_edges_list(&mut self) {
        // UE-522: live inputs (buffers/git/diagnostics/memory/trace/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🕸 Architecture edge extraction (RP-02)",
            "coupling, cycles and forbidden directions from the index",
            crate::core::ai_live_r37_context::architecture_edges_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_doc_claims_list(&mut self) {
        // UE-523: live inputs (buffers/git/diagnostics/memory/trace/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "📑 Doc-claim extraction audit (RP-03)",
            "claims linked to evidence or named unverified",
            crate::core::ai_live_r37_context::doc_claims_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_caller_extraction_list(&mut self) {
        // UE-525: live inputs (buffers/git/diagnostics/memory/trace/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🎯 Blast-radius caller extraction (RP-02)",
            "callers, tests and types ranked by risk",
            crate::core::ai_live_r37_context::caller_extraction_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_context_refresh_list(&mut self) {
        // UE-527: live inputs (buffers/git/diagnostics/memory/trace/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "♻ Stale-context refresh planner (RP-02)",
            "refresh order by value per token, budget-bound",
            crate::core::ai_live_r37_context::context_refresh_lines_live(&inputs),
        );
    }

    // ---- UE round 28: AI improvements only (UE-541..UE-560) ----
    pub(in crate::app) fn ai_emission_contract_list(&mut self) {
        // UE-541: live inputs (roster/contracts/trace/policy/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "📡 Turn-outcome emission contract (RP-05)",
            "sequenced emission, backpressure and drops gated",
            crate::core::ai_live_r38_context::emission_contract_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_extraction_jobs_list(&mut self) {
        // UE-542: live inputs (timed workspace scan/policy/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🗂 Index extraction job planner (RP-02)",
            "incremental by revision, dependency-ordered, budget-bound",
            crate::core::ai_live_r38_context::extraction_jobs_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_context_seal_list(&mut self) {
        // UE-547: live inputs (buffers/git/diagnostics/memory/contracts).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔏 Context pack provenance seal (RP-02)",
            "facts linked to revisions, hypotheses labeled",
            crate::core::ai_live_r38_context::context_seal_lines_live(&inputs),
        );
    }

    // ---- UE round 29: AI improvements only (UE-561..UE-580) ----
    pub(in crate::app) fn ai_emitter_registration_list(&mut self) {
        // UE-561: live inputs (roster/contracts/trace/policy/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "📡 Turn-outcome emitter registration (RP-05)",
            "register before emitting; unregistered outcomes rejected",
            crate::core::ai_live_r38_context::emitter_registration_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_extraction_execution_list(&mut self) {
        // UE-562: live inputs (timed workspace scan/policy/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🗂 Index extraction execution ledger (RP-02)",
            "executed vs planned: pin, order, completeness, budget",
            crate::core::ai_live_r38_context::extraction_execution_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_seal_consumption_list(&mut self) {
        // UE-567: live inputs (sealed packs/roster/trace/git).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔏 Context seal consumption verification (RP-02)",
            "broken seals refused, hypotheses stay labeled",
            crate::core::ai_live_r38_context::seal_consumption_lines_live(&inputs),
        );
    }

    // ---- UE round 30: AI improvements only (UE-581..UE-600) ----
    pub(in crate::app) fn ai_emitter_persistence_list(&mut self) {
        // UE-581: live inputs (roster/contracts/trace/policy/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "💾 Emitter Registry Persistence and Recovery (RP-05)",
            "registry survives restart; sequences continue, never duplicate",
            crate::core::ai_live_r38_context::emitter_persistence_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_extraction_feed_list(&mut self) {
        // UE-582: live inputs (timed workspace scan/git/policy/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🌊 Extraction Feed Freshness and Event Loss (RP-02)",
            "dropped events force a rescan, never silent staleness",
            crate::core::ai_live_r38_context::extraction_feed_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_seal_site_list(&mut self) {
        // UE-587: live inputs (source site scan/sealed packs/ledgers).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🚪 Seal Verification at Consumption Sites (RP-02)",
            "every consumption site verifies before first use",
            crate::core::ai_live_r38_context::seal_site_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_bench_provenance_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "📐 Bench Harness Profile Provenance",
            "harness, machine, warmup and variance decide if a profile testifies",
            crate::core::ai_live_r39_continuity::bench_provenance_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_stale_context_guard_list(&mut self) {
        // UE-604: latest pack/claims vs current file + buffer revisions.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧊 Context-Pack Staleness Invalidation (RP-02)",
            "edits invalidate claims; stale context never prompts",
            crate::core::ai_live_r39_custody::context_staleness_guard_lines_live(&inputs),
        );
    }

    /// UE-202: snapshot the live editor context for the generator.
    /// `None` when invented menus are disabled or the file is secret.
    pub(in crate::app) fn ai_menu_context(
        &self,
        origin: crate::core::ai_menu::MenuOrigin,
    ) -> Option<crate::core::ai_menu::MenuContext> {
        use crate::core::ai_menu::{DiagSummary, MenuContext};
        if !self.preferences.editor.ai_menus {
            return None;
        }
        let mut ctx = MenuContext {
            origin,
            git_branch: self.git_branch.clone(),
            ..Default::default()
        };
        if let Some(e) = self.editor() {
            if let Some(path) = &e.doc.path {
                if Self::ai_menu_path_is_secret(path) {
                    return None;
                }
                ctx.rel_path = crate::search::relative(&self.explorer.root, path);
                ctx.diagnostics = self
                    .lsp
                    .diagnostics_for(path)
                    .iter()
                    .map(|d| DiagSummary {
                        line: d.line,
                        severity: d.severity,
                        message: d.message.clone(),
                        source: d.source.clone(),
                    })
                    .collect();
            }
            ctx.file_name = e.doc.name();
            if ctx.rel_path.is_empty() {
                ctx.rel_path = ctx.file_name.clone();
            }
            ctx.language = e.language().to_string();
            let (line, _) = e.cursor();
            ctx.caret_line = line;
            ctx.caret_line_text = e.doc.line_str(line);
            ctx.dirty = e.doc.is_dirty();
            if !e.sel.is_empty() {
                // Cap what leaves the buffer; the generator caps again
                // before anything reaches a prompt.
                ctx.selection = e.selected_text().chars().take(4_000).collect();
            }
            if let Some(word) = self.symbol_under_caret() {
                ctx.symbol = Some((word.text, word.kind.label().to_string()));
            }
            // UE-227: box selection + find matches shape invented entries.
            if let Some(block) = e.block {
                let (lo, hi) = block.lines();
                ctx.box_lines = hi + 1 - lo;
            }
        }
        if self.find.visible && !self.find.query.is_empty() {
            ctx.find_query = self.find.query.clone();
            ctx.find_matches = self.find.matches.len();
        }
        // UE-221: terminal tail (capped; generator redacts secret lines).
        if let Some(term) = self
            .terminals
            .iter()
            .find(|t| t.focused)
            .or_else(|| self.terminals.last())
        {
            ctx.terminal_title = term.title.clone();
            let tail: Vec<&str> = term
                .lines
                .iter()
                .rev()
                .take(40)
                .map(String::as_str)
                .collect();
            ctx.terminal_tail = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
        }
        // UE-223: git working-tree shape (only probed for the Git menu,
        // so other menus never pay for a subprocess).
        ctx.dirty_buffers = self.editors.iter().filter(|e| e.doc.is_dirty()).count();
        if origin == crate::core::ai_menu::MenuOrigin::Git {
            // UE-343: never shell out on menu open; the async SCM
            // refresh keeps this count current.
            ctx.changed_files = self.git_changed_cache;
        }
        // UE-224: agent conversation shape.
        ctx.agent_state = match &self.agent.state {
            AgentState::Idle => "idle".into(),
            AgentState::NoAgent => "no agent configured".into(),
            AgentState::Starting => "starting".into(),
            AgentState::Ready => "ready".into(),
            AgentState::Working => "working".into(),
            AgentState::Failed(e) => format!("failed: {e}"),
        };
        ctx.agent_entries = self.agent.entries.len();
        Some(ctx)
    }
}

// ============================================================ UE-205/223/228
// Live model enrichment streaming into an OPEN invented-AI menu.
//
// Round 40 landed the core half (`EnrichmentStream`, `MenuToken`,
// `enrichment_request` in core::ai_menu); this is the app-side hook it
// left: when a palette/context/AI menu with invented entries opens, the
// heuristic entries render instantly (unchanged), then a background
// thread streams a model reply through the existing provider path
// (custom endpoint when configured, else the local ONNX endpoint — the
// same resolution multiline completions use) and each completed
// suggestion line merges into the still-open menu via the core stream
// (dedupe, cap, read-only risk ceiling). The settings toggle/cap gate
// the whole path through `ai_menu_context` + `enrichment_request`;
// secret files never reach a prompt (`ai_menu_context` returns None).
//
// State lives in a thread-local rather than on `App`: enrichment is
// main-thread UI state (both surfaces drive `App` from one thread; the
// model thread only sends channel events), and this keeps the packet
// inside its owned files. The coordinator's one-line tick hook
// (`poll_menu_enrichment` from `App::tick`) makes merges land without
// a keypress; `palette_key` also polls so merges land on the next
// keystroke even before that hook is integrated.
//
// Staleness: the context is pinned at menu-open (a palette is modal —
// the caret cannot move under it), so the guards are the generation
// token (bumped on close and on every new-context start), the palette
// mode recorded at start, and the core stream's own token check
// against the pinned context. Late chunks for a closed/superseded
// menu are dropped, never resurrecting entries. Desktop native menus
// re-derive the context every frame, so a fingerprint change there
// starts a fresh round under a new generation instead.

use crate::core::ai_menu::{
    EnrichmentStream, InventedEntry, MenuContext, MenuOrigin, MenuToken, Risk, context_fingerprint,
    enrichment_request,
};
use std::cell::RefCell;
use std::sync::mpsc::{Receiver, channel};

/// How long a failed enrichment round suppresses new model calls, so a
/// down local server does not get hammered on every menu open.
const ENRICHMENT_FAILURE_COOLDOWN: Duration = Duration::from_secs(60);
/// How long a completed round's merged menu is reused for the same
/// context fingerprint instead of calling the model again.
const ENRICHMENT_CACHE_TTL: Duration = Duration::from_secs(300);
/// Hard budget for one enrichment stream (connect + full reply).
const ENRICHMENT_BUDGET: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq, Eq)]
enum EnrichmentStatus {
    Streaming,
    Done {
        accepted: usize,
    },
    /// Honest unavailable state: no model configured, auth missing,
    /// provider error, cooldown, menus disabled/secret file.
    Unavailable(String),
}

enum EnrichmentEvent {
    Chunk(u64, String),
    Done(u64, Result<(), String>),
}

struct LiveEnrichment {
    generation: u64,
    origin: MenuOrigin,
    /// Palette mode the round was started for (`None` = desktop native
    /// menu, which reads `merged` through the getter instead).
    mode: Option<PaletteMode>,
    /// Context pinned at menu-open; the stream's token checks against it.
    ctx: MenuContext,
    stream: EnrichmentStream,
    rx: Option<Receiver<EnrichmentEvent>>,
    status: EnrichmentStatus,
    /// Heuristic base first, then the merged menu as lines land.
    merged: Vec<InventedEntry>,
}

#[derive(Default)]
struct EnrichmentRuntime {
    generation: u64,
    live: Option<LiveEnrichment>,
    /// (fingerprint, merged menu, completed at), newest last, capped.
    cache: Vec<(u64, Vec<InventedEntry>, Instant)>,
    last_failure: Option<(Instant, String)>,
    /// Status of the most recent round that never got a live stream
    /// (disabled/secret/no model), for the honest panel line.
    last_unavailable: Option<String>,
}

thread_local! {
    static MENU_ENRICHMENT: RefCell<EnrichmentRuntime> =
        RefCell::new(EnrichmentRuntime::default());
}

/// Model id for an enrichment call: the configured model, else the
/// local ONNX default; a custom provider with no model named is an
/// honest unavailable, never a guessed model id.
fn enrichment_model(uses_custom: bool, configured: &str) -> Option<String> {
    let configured = configured.trim();
    if !configured.is_empty() {
        Some(configured.to_string())
    } else if uses_custom {
        None
    } else {
        Some(crate::provider::LOCAL_MODEL.to_string())
    }
}

fn enrichment_cooldown_active(elapsed_since_failure: Option<Duration>) -> bool {
    elapsed_since_failure.is_some_and(|d| d < ENRICHMENT_FAILURE_COOLDOWN)
}

fn invented_row_meta(entry: &InventedEntry) -> crate::core::palette_info::RowMeta {
    crate::core::palette_info::RowMeta {
        title: entry.title.clone(),
        description: entry.description.clone(),
        category: entry.category.to_string(),
        domain: crate::core::palette_info::Domain::Ai,
        slug: String::new(),
        keys: String::new(),
        usage: 0,
        kind: crate::core::palette_info::RowKind::Invented,
        effect: "runs via the agent permission flow",
        risk: entry.risk.label().to_string(),
        contextual: true,
    }
}

/// Splice a merged invented-entry menu into an open palette, replacing
/// the contiguous AI row block (prefix in Commands, everything in
/// AiMenu, suffix in ContextMenu) and keeping every parallel vec
/// (`hints`, `ai_rows`, and where populated `cmd_order`/`rows_meta`)
/// aligned. Returns the item index selection should land on after a
/// refilter, or `None` when nothing changed / the layout is not the
/// expected contiguous block (never guess at a foreign layout).
fn splice_ai_rows(p: &mut Palette, merged: &[InventedEntry]) -> Option<usize> {
    if p.ai_entries == merged || p.ai_rows.len() != p.items.len() {
        return None;
    }
    let positions: Vec<usize> = p
        .ai_rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.is_some())
        .map(|(i, _)| i)
        .collect();
    let (&start, count) = (positions.first()?, positions.len());
    if count != p.ai_entries.len()
        || positions.iter().enumerate().any(|(k, &i)| i != start + k)
        || p.hints.len() != p.items.len()
    {
        return None;
    }
    let old_len = p.items.len();
    let selected_item = p.filtered.get(p.selected).map(|s| s.index);
    let delta = merged.len() as isize - count as isize;
    let _: Vec<_> = p
        .items
        .splice(start..start + count, merged.iter().map(|e| e.title.clone()))
        .collect();
    let _: Vec<_> = p
        .hints
        .splice(start..start + count, merged.iter().map(|e| e.hint()))
        .collect();
    let _: Vec<_> = p
        .ai_rows
        .splice(start..start + count, (0..merged.len()).map(Some))
        .collect();
    if p.cmd_order.len() == old_len {
        let _: Vec<_> = p
            .cmd_order
            .splice(start..start + count, vec![usize::MAX; merged.len()])
            .collect();
    }
    if p.rows_meta.len() == old_len {
        let _: Vec<_> = p
            .rows_meta
            .splice(start..start + count, merged.iter().map(invented_row_meta))
            .collect();
    }
    p.ai_entries = merged.to_vec();
    // The ranked cache keys on item count; a same-length merge would
    // otherwise keep stale filtered indices.
    p.ranked_query = None;
    p.ranked_tail = Vec::new();
    let target = match selected_item {
        Some(i) if i < start => i,
        Some(i) if i >= start + count => (i as isize + delta).max(0) as usize,
        Some(i) => start + (i - start).min(merged.len().saturating_sub(1)),
        None => start,
    };
    Some(target.min(p.items.len().saturating_sub(1)))
}

/// Streaming OpenAI-compatible chat completion for enrichment prompts:
/// `on_delta` receives each text delta as it arrives (the core stream
/// buffers partial lines). Same transport shape as multiline
/// completions: no redirects, per-call budget, sanitized errors.
fn stream_enrichment(
    endpoint: &str,
    model: &str,
    key: Option<&str>,
    prompt: &str,
    on_delta: &mut dyn FnMut(&str),
) -> Result<(), String> {
    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(2)))
        .timeout_per_call(Some(ENRICHMENT_BUDGET))
        .max_idle_connections(0)
        .build()
        .new_agent();
    let body = json!({
        "model": model,
        "messages": [{"role": "user", "content": prompt}],
        "temperature": 0.4,
        "max_tokens": 512,
        "stream": true,
    })
    .to_string();
    let mut request = agent
        .post(format!("{endpoint}/chat/completions"))
        .header("Content-Type", "application/json");
    if let Some(key) = key {
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let resp = request
        .send(body.as_str())
        .map_err(|e| crate::provider::sanitize(&e.to_string(), None))?;
    let status = resp.status().as_u16();
    let mut reader = std::io::BufReader::new(resp.into_body().into_reader());
    if status != 200 {
        let mut text = String::new();
        let _ =
            std::io::Read::read_to_string(&mut std::io::Read::take(&mut reader, 4096), &mut text);
        return Err(format!(
            "HTTP {status}: {}",
            crate::provider::sanitize(text.trim(), None)
                .chars()
                .take(200)
                .collect::<String>()
        ));
    }
    use std::io::BufRead;
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => return Err(e.to_string()),
        }
        let line = line.trim();
        if let Some(data) = line.strip_prefix("data:") {
            let data = data.trim();
            if data == "[DONE]" {
                break;
            }
            if let Ok(value) = serde_json::from_str::<Value>(data)
                && let Some(delta) = value
                    .pointer("/choices/0/delta/content")
                    .and_then(Value::as_str)
                && !delta.is_empty()
            {
                on_delta(delta);
            }
        } else if line.starts_with('{')
            && let Ok(value) = serde_json::from_str::<Value>(line)
            && let Some(content) = value
                .pointer("/choices/0/message/content")
                .and_then(Value::as_str)
            && !content.is_empty()
        {
            // Non-streaming JSON despite stream:true.
            on_delta(content);
        }
    }
    Ok(())
}

impl App {
    /// UE-228: start (or reuse) enrichment for the just-opened palette,
    /// whose heuristic AI rows are already rendered. Never blocks open:
    /// the model call runs on a background thread and merges through
    /// [`App::poll_menu_enrichment`].
    pub(in crate::app) fn start_menu_enrichment(&mut self, origin: MenuOrigin) {
        let Some(p) = &self.palette else { return };
        if p.ai_entries.is_empty() {
            return;
        }
        let (mode, base) = (p.mode, p.ai_entries.clone());
        self.ensure_menu_enrichment(origin, base, Some(mode));
        // Cache-hit rounds merge immediately; streaming rounds merge in poll.
        self.apply_menu_enrichment_to_palette();
    }

    /// UE-205 (desktop native editor menu): invented entries with live
    /// enrichment — heuristic entries instantly, model entries merged
    /// in as they stream. Safe to call every frame while the native
    /// menu is open; a changed context starts a fresh round, an
    /// unchanged one reuses the in-flight/completed round.
    pub fn invented_ai_entries_enriched(&mut self, origin: MenuOrigin) -> Vec<InventedEntry> {
        let base = self.invented_ai_entries(origin);
        if base.is_empty() {
            return base;
        }
        self.ensure_menu_enrichment(origin, base.clone(), None);
        self.poll_menu_enrichment();
        MENU_ENRICHMENT.with(|rt| {
            let rt = rt.borrow();
            match &rt.live {
                Some(live) if live.origin == origin && !live.merged.is_empty() => {
                    live.merged.clone()
                }
                _ => base,
            }
        })
    }

    /// Honest one-line enrichment state for panels/native menus.
    pub fn menu_enrichment_status(&self) -> String {
        MENU_ENRICHMENT.with(|rt| {
            let rt = rt.borrow();
            match &rt.live {
                Some(live) => match &live.status {
                    EnrichmentStatus::Streaming => format!(
                        "enrichment streaming ({} model entr{} merged so far, {} chunk(s) dropped as stale)",
                        live.stream.accepted(),
                        if live.stream.accepted() == 1 { "y" } else { "ies" },
                        live.stream.dropped_chunks(),
                    ),
                    EnrichmentStatus::Done { accepted } => {
                        format!("enrichment done: {accepted} model entries merged under cap/dedupe")
                    }
                    EnrichmentStatus::Unavailable(reason) => {
                        format!("enrichment unavailable: {reason} — local entries only")
                    }
                },
                None => match &rt.last_unavailable {
                    Some(reason) => {
                        format!("enrichment unavailable: {reason} — local entries only")
                    }
                    None => "no enrichment round yet — open an invented-AI menu".to_string(),
                },
            }
        })
    }

    fn ensure_menu_enrichment(
        &mut self,
        origin: MenuOrigin,
        base: Vec<InventedEntry>,
        mode: Option<PaletteMode>,
    ) {
        let Some(ctx) = self.ai_menu_context(origin) else {
            // Toggle off or secret file: no prompt is ever built.
            MENU_ENRICHMENT.with(|rt| {
                let mut rt = rt.borrow_mut();
                rt.generation += 1;
                rt.live = None;
                rt.last_unavailable = Some("invented menus disabled or secret file".to_string());
            });
            return;
        };
        let fingerprint = context_fingerprint(&ctx);
        // Reuse an in-flight/completed round for this exact context.
        let reused = MENU_ENRICHMENT.with(|rt| {
            let mut rt = rt.borrow_mut();
            match &mut rt.live {
                Some(live)
                    if live.origin == origin
                        && live.stream.token().fingerprint == fingerprint
                        && !matches!(live.status, EnrichmentStatus::Unavailable(_)) =>
                {
                    if mode.is_some() {
                        live.mode = mode;
                    }
                    true
                }
                _ => false,
            }
        });
        if reused {
            return;
        }
        let cap = usize::from(self.preferences.editor.ai_menu_cap);
        let Some(request) = enrichment_request(&ctx, &base, cap, Risk::ReadOnly) else {
            MENU_ENRICHMENT.with(|rt| {
                let mut rt = rt.borrow_mut();
                rt.generation += 1;
                rt.live = None;
                rt.last_unavailable = Some("invented-entry cap is 0".to_string());
            });
            return;
        };
        // Resolve the provider before spawning so misconfiguration is an
        // immediate honest unavailable, not a thread that dies quietly.
        let agent_cfg = self.preferences.agent.clone();
        let endpoint = crate::provider::endpoint(&agent_cfg);
        let resolved = enrichment_model(agent_cfg.uses_custom(), &agent_cfg.model)
            .ok_or_else(|| {
                "custom provider selected but no model configured (Settings → Agent)".to_string()
            })
            .and_then(|model| {
                crate::provider::authorization(&agent_cfg, &endpoint)
                    .map(|key| (model, key.map(|s| s.expose().to_string())))
            });
        let (model, key) = match resolved {
            Ok(pair) => pair,
            Err(reason) => {
                MENU_ENRICHMENT.with(|rt| {
                    let mut rt = rt.borrow_mut();
                    rt.generation += 1;
                    let generation = rt.generation;
                    rt.live = Some(LiveEnrichment {
                        generation,
                        origin,
                        mode,
                        stream: EnrichmentStream::new(
                            MenuToken::new(generation, &ctx),
                            request,
                            base.clone(),
                        ),
                        ctx,
                        rx: None,
                        status: EnrichmentStatus::Unavailable(reason),
                        merged: base,
                    });
                });
                return;
            }
        };
        MENU_ENRICHMENT.with(|rt| {
            let mut rt = rt.borrow_mut();
            rt.generation += 1;
            let generation = rt.generation;
            // Fresh cache hit: merged menu now, no model call.
            let now = Instant::now();
            rt.cache
                .retain(|(_, _, at)| now.duration_since(*at) < ENRICHMENT_CACHE_TTL);
            if let Some((_, merged, _)) = rt.cache.iter().find(|(fp, _, _)| *fp == fingerprint) {
                let merged = merged.clone();
                let accepted = merged.iter().filter(|e| e.category == "Invent").count();
                rt.live = Some(LiveEnrichment {
                    generation,
                    origin,
                    mode,
                    stream: EnrichmentStream::new(
                        MenuToken::new(generation, &ctx),
                        request,
                        base.clone(),
                    ),
                    ctx,
                    rx: None,
                    status: EnrichmentStatus::Done { accepted },
                    merged,
                });
                return;
            }
            // Failure cooldown: keep showing local entries, say why.
            let elapsed = rt
                .last_failure
                .as_ref()
                .map(|(at, _)| now.duration_since(*at));
            if enrichment_cooldown_active(elapsed) {
                let reason = rt
                    .last_failure
                    .as_ref()
                    .map(|(_, r)| r.clone())
                    .unwrap_or_default();
                rt.live = Some(LiveEnrichment {
                    generation,
                    origin,
                    mode,
                    stream: EnrichmentStream::new(
                        MenuToken::new(generation, &ctx),
                        request,
                        base.clone(),
                    ),
                    ctx,
                    rx: None,
                    status: EnrichmentStatus::Unavailable(format!(
                        "{reason} (retrying after cooldown)"
                    )),
                    merged: base,
                });
                return;
            }
            let (tx, rx) = channel::<EnrichmentEvent>();
            let prompt = request.prompt.clone();
            std::thread::spawn(move || {
                let result =
                    stream_enrichment(&endpoint, &model, key.as_deref(), &prompt, &mut |delta| {
                        let _ = tx.send(EnrichmentEvent::Chunk(generation, delta.to_string()));
                    });
                let _ = tx.send(EnrichmentEvent::Done(generation, result));
            });
            rt.live = Some(LiveEnrichment {
                generation,
                origin,
                mode,
                stream: EnrichmentStream::new(
                    MenuToken::new(generation, &ctx),
                    request,
                    base.clone(),
                ),
                ctx,
                rx: Some(rx),
                status: EnrichmentStatus::Streaming,
                merged: base,
            });
        });
    }

    /// Drain streamed chunks into the open menu. True when the frame
    /// changed (entries merged or status transitioned). Coordinator
    /// hook: call from `App::tick` so merges land without a keypress.
    pub(in crate::app) fn poll_menu_enrichment(&mut self) -> bool {
        let (changed, toast) = MENU_ENRICHMENT.with(|rt| {
            let mut rt = rt.borrow_mut();
            let mut changed = false;
            let mut toast: Option<String> = None;
            // Collect first: the stream borrow and the cache/failure
            // bookkeeping both live in `rt`.
            let events: Vec<EnrichmentEvent> = match rt.live.as_ref().and_then(|l| l.rx.as_ref()) {
                Some(rx) => rx.try_iter().collect(),
                None => Vec::new(),
            };
            if events.is_empty() {
                return (false, None);
            }
            let mut completed: Option<(u64, Vec<InventedEntry>)> = None;
            let mut failed: Option<String> = None;
            if let Some(live) = &mut rt.live {
                // Context pinned at menu-open (see module note above).
                let pinned = live.ctx.clone();
                for event in events {
                    match event {
                        EnrichmentEvent::Chunk(generation, delta)
                            if generation == live.generation =>
                        {
                            if let Some(menu) = live.stream.feed_chunk(generation, &pinned, &delta)
                                && menu != live.merged
                            {
                                live.merged = menu;
                                changed = true;
                            }
                        }
                        EnrichmentEvent::Done(generation, Ok(()))
                            if generation == live.generation =>
                        {
                            if let Some(menu) = live.stream.finish(generation, &pinned) {
                                live.merged = menu;
                            }
                            live.status = EnrichmentStatus::Done {
                                accepted: live.stream.accepted(),
                            };
                            live.rx = None;
                            completed =
                                Some((live.stream.token().fingerprint, live.merged.clone()));
                            changed = true;
                        }
                        EnrichmentEvent::Done(generation, Err(reason))
                            if generation == live.generation =>
                        {
                            live.status = EnrichmentStatus::Unavailable(reason.clone());
                            live.rx = None;
                            // Only the explicit AI menu toasts; the
                            // command palette/context menu stay silent
                            // (status line carries it) so a down model
                            // never spams routine opens.
                            if live.mode == Some(PaletteMode::AiMenu) {
                                toast = Some(format!(
                                    "Menu enrichment unavailable: {reason} — showing local entries"
                                ));
                            }
                            failed = Some(reason);
                            changed = true;
                        }
                        _ => {} // stale generation: dropped
                    }
                }
            }
            if let Some((fingerprint, merged)) = completed {
                rt.cache.retain(|(fp, _, _)| *fp != fingerprint);
                rt.cache.push((fingerprint, merged, Instant::now()));
                if rt.cache.len() > 8 {
                    rt.cache.remove(0);
                }
            }
            if let Some(reason) = failed {
                rt.last_failure = Some((Instant::now(), reason));
            }
            (changed, toast)
        });
        let spliced = changed && self.apply_menu_enrichment_to_palette();
        if let Some(message) = toast {
            self.toast(message, ToastKind::Info);
        }
        changed || spliced
    }

    /// Merge the live round's current menu into the open palette when
    /// it is still the palette the round was started for.
    fn apply_menu_enrichment_to_palette(&mut self) -> bool {
        let merged = MENU_ENRICHMENT.with(|rt| {
            let rt = rt.borrow();
            match &rt.live {
                Some(live) if live.mode.is_some() => Some((live.mode, live.merged.clone())),
                _ => None,
            }
        });
        let Some((mode, merged)) = merged else {
            return false;
        };
        let target = match &mut self.palette {
            Some(p) if Some(p.mode) == mode => splice_ai_rows(p, &merged),
            _ => None,
        };
        let Some(target) = target else {
            return false;
        };
        self.refilter();
        if let Some(p) = &mut self.palette {
            // refilter resets selection; land back on the same row
            // (or its clamped AI-block neighbour) when it still matches.
            if let Some(pos) = p.filtered.iter().position(|s| s.index == target) {
                p.selected = pos;
                if p.selected < p.scroll {
                    p.scroll = p.selected;
                }
            }
        }
        true
    }

    /// Menu closed/superseded: bump the generation and invalidate the
    /// stream so late chunks are dropped. Cache survives for reopen.
    pub(in crate::app) fn close_menu_enrichment(&mut self) {
        MENU_ENRICHMENT.with(|rt| {
            let mut rt = rt.borrow_mut();
            rt.generation += 1;
            if let Some(live) = &mut rt.live {
                live.stream.invalidate();
            }
            rt.live = None;
        });
    }
}

#[cfg(test)]
mod enrichment_tests {
    use super::*;
    use crate::core::ai_menu::Risk;

    fn entry(title: &str) -> InventedEntry {
        InventedEntry {
            title: format!("✦ AI: {title}"),
            description: format!("{title} description"),
            prompt: format!("do {title}"),
            category: "Invent",
            risk: Risk::ReadOnly,
        }
    }

    #[test]
    fn splice_commands_prefix_keeps_command_rows_and_selection() {
        let base = vec![entry("explain"), entry("test")];
        let mut p = Palette {
            mode: PaletteMode::Commands,
            items: vec![
                base[0].title.clone(),
                base[1].title.clone(),
                "Save File".into(),
                "Quit".into(),
            ],
            hints: vec!["a".into(), "b".into(), "save".into(), "quit".into()],
            ai_entries: base.clone(),
            ai_rows: vec![Some(0), Some(1), None, None],
            cmd_order: vec![usize::MAX, usize::MAX, 3, 4],
            rows_meta: vec![
                invented_row_meta(&base[0]),
                invented_row_meta(&base[1]),
                invented_row_meta(&base[0]),
                invented_row_meta(&base[0]),
            ],
            filtered: (0..4)
                .map(|index| crate::fuzzy::Scored {
                    index,
                    score: 0,
                    positions: Vec::new(),
                })
                .collect(),
            selected: 3, // "Quit"
            ..Palette::default()
        };
        let merged = vec![base[0].clone(), entry("model idea"), base[1].clone()];
        let target = splice_ai_rows(&mut p, &merged).expect("spliced");
        assert_eq!(p.items.len(), 5);
        assert_eq!(p.items[1], "✦ AI: model idea");
        assert_eq!(p.items[3], "Save File");
        assert_eq!(p.ai_rows, vec![Some(0), Some(1), Some(2), None, None]);
        assert_eq!(p.cmd_order, vec![usize::MAX, usize::MAX, usize::MAX, 3, 4]);
        assert_eq!(p.rows_meta.len(), 5);
        assert_eq!(p.rows_meta[1].title, "✦ AI: model idea");
        assert_eq!(target, 4, "selection stays on Quit, shifted by the merge");
        assert!(p.ranked_query.is_none());
    }

    #[test]
    fn splice_context_suffix_and_no_change() {
        let base = vec![entry("explain")];
        let mut p = Palette {
            mode: PaletteMode::ContextMenu,
            items: vec!["Cut".into(), "Copy".into(), base[0].title.clone()],
            hints: vec!["x".into(), "c".into(), base[0].hint()],
            ai_entries: base.clone(),
            ai_rows: vec![None, None, Some(0)],
            ..Palette::default()
        };
        // Identical menu: no splice, no refilter churn.
        assert_eq!(splice_ai_rows(&mut p, &base), None);
        let merged = vec![base[0].clone(), entry("model idea")];
        assert!(splice_ai_rows(&mut p, &merged).is_some());
        assert_eq!(p.items[..2], ["Cut".to_string(), "Copy".to_string()]);
        assert_eq!(p.ai_rows, vec![None, None, Some(0), Some(1)]);
        assert!(p.cmd_order.is_empty(), "unpopulated parallels stay empty");
    }

    #[test]
    fn splice_refuses_noncontiguous_layout() {
        let base = vec![entry("a"), entry("b")];
        let mut p = Palette {
            items: vec![base[0].title.clone(), "Save".into(), base[1].title.clone()],
            hints: vec!["a".into(), "s".into(), "b".into()],
            ai_entries: base,
            ai_rows: vec![Some(0), None, Some(1)],
            ..Palette::default()
        };
        assert_eq!(splice_ai_rows(&mut p, &[entry("x")]), None);
        assert_eq!(p.items.len(), 3, "foreign layout untouched");
    }

    #[test]
    fn model_resolution_and_cooldown() {
        assert_eq!(enrichment_model(true, " gpt-x ").as_deref(), Some("gpt-x"));
        assert_eq!(enrichment_model(true, ""), None);
        assert_eq!(
            enrichment_model(false, "").as_deref(),
            Some(crate::provider::LOCAL_MODEL)
        );
        assert!(!enrichment_cooldown_active(None));
        assert!(enrichment_cooldown_active(Some(Duration::from_secs(5))));
        assert!(!enrichment_cooldown_active(Some(Duration::from_secs(61))));
    }
}
