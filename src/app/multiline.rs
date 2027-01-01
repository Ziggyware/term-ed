//! App integration for advanced multi-line ghost completions:
//! context gathering, source composition with fallback chain
//! (deterministic instant -> local model -> AI provider), streaming
//! model requests with cancellation/stale discard, acceptance
//! granularity, telemetry panel and viability guidance.

use super::*;
use crate::config::MultilineCompletionConfig;
use crate::core::multiline_completion as mlc;
use mlc::{Accept, Candidate, Context, ModelEvent, Source};

impl App {
    /// Resolve effective config: user settings, workspace overlay
    /// (`.termed/completions.json`, same shape) when permitted, then
    /// per-language overrides. None = completions off here.
    pub(in crate::app) fn mlc_config(&self) -> Option<MultilineCompletionConfig> {
        let mut cfg = self.preferences.intellisense.multiline.clone();
        if cfg.workspace_overrides {
            let path = self.explorer.root.join(".termed/completions.json");
            if let Ok(text) = std::fs::read_to_string(&path)
                && let Ok(overlay) = serde_json::from_str::<Value>(&text)
                && let Ok(mut base) = serde_json::to_value(&cfg)
            {
                merge_json(&mut base, overlay);
                if let Ok(merged) = serde_json::from_value::<MultilineCompletionConfig>(base) {
                    cfg = merged;
                }
            }
        }
        let language = self
            .editor()
            .and_then(|e| e.doc.path.as_ref())
            .map(|p| mlc::language_of(&p.to_string_lossy()))
            .unwrap_or_else(|| "text".into());
        cfg.for_language(&language)
    }

    fn mlc_context(&self, cfg: &MultilineCompletionConfig) -> Option<Context> {
        let e = self.editor()?;
        if !e.sel.is_empty() || e.doc.is_read_only() {
            return None;
        }
        let (line, col) = e.cursor();
        let path = e
            .doc
            .path
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let language = mlc::language_of(&path);
        let first = line.saturating_sub(cfg.prefix_lines);
        let mut prefix = String::new();
        for l in first..line {
            prefix.push_str(&e.doc.line_str(l));
            prefix.push('\n');
        }
        let line_text = e.doc.line_str(line);
        let line_prefix: String = line_text.chars().take(col).collect();
        prefix.push_str(&line_prefix);
        let line_suffix: String = line_text.chars().skip(col).collect();
        let mut suffix = line_suffix;
        let last = (line + cfg.suffix_lines).min(e.doc.len_lines().saturating_sub(1));
        for l in line + 1..=last {
            suffix.push('\n');
            suffix.push_str(&e.doc.line_str(l));
        }
        let indent: String = line_text
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        // Enclosing scope: signature-ish lines above with less indent.
        let mut scope = Vec::new();
        let mut seen_indent = usize::MAX;
        for l in (0..line).rev().take(200) {
            let text = e.doc.line_str(l);
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let ind = text.len() - text.trim_start().len();
            if ind < seen_indent
                && (trimmed.ends_with('{')
                    || trimmed.ends_with(':')
                    || trimmed.contains("fn ")
                    || trimmed.contains("class ")
                    || trimmed.contains("impl "))
            {
                scope.push(trimmed.to_string());
                seen_indent = ind;
                if ind == 0 || scope.len() >= 4 {
                    break;
                }
            }
        }
        scope.reverse();
        let imports: Vec<String> = (0..e.doc.len_lines().min(80))
            .map(|l| e.doc.line_str(l))
            .filter(|l| {
                let t = l.trim_start();
                t.starts_with("use ")
                    || t.starts_with("import ")
                    || t.starts_with("using ")
                    || t.starts_with("from ")
                    || t.starts_with("#include")
            })
            .take(24)
            .collect();
        // Identifier grounding set: buffer + workspace index symbols.
        let mut identifiers: HashSet<String> = mlc::identifiers_in(&format!("{prefix} {suffix}"))
            .into_iter()
            .collect();
        let mut retrieved = Vec::new();
        if cfg.use_workspace_index
            && let Some(index) = &self.workspace_index
        {
            for entry in &index.entries {
                identifiers.insert(entry.name.clone());
            }
            // Retrieval-augmented completion: signatures matching the
            // identifiers around the caret, most relevant first.
            let mut query_terms: Vec<String> = mlc::identifiers_in(&line_prefix);
            query_terms.extend(scope.iter().flat_map(|s| mlc::identifiers_in(s)));
            query_terms.sort();
            query_terms.dedup();
            for term in query_terms.iter().take(6) {
                for entry in index.search(term, 3) {
                    let sig = format!("{} ({}:{})", entry.signature, entry.path, entry.line + 1);
                    if !retrieved.contains(&sig) {
                        retrieved.push(sig);
                    }
                }
                if retrieved.len() >= 12 {
                    break;
                }
            }
        }
        let diagnostics = if cfg.use_diagnostics {
            e.doc
                .path
                .as_ref()
                .map(|p| {
                    self.lsp
                        .diagnostics_for(p)
                        .iter()
                        .filter(|d| d.line.abs_diff(line) <= 20)
                        .map(|d| d.message.clone())
                        .take(6)
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        Some(Context {
            language,
            path,
            prefix,
            suffix,
            line_prefix,
            indent,
            scope,
            imports,
            identifiers,
            recent_edits: if cfg.use_recent_edits {
                self.multiline.recent_edits.clone()
            } else {
                Vec::new()
            },
            retrieved,
            diagnostics,
            revision: e.doc.rope.len_chars() as u64 ^ ((line as u64) << 32) ^ (col as u64),
            line,
            col,
        })
    }

    /// Deterministic + LSP-snippet candidates, instant.
    fn mlc_instant_candidates(
        &self,
        ctx: &Context,
        cfg: &MultilineCompletionConfig,
    ) -> Vec<Candidate> {
        let mut out = Vec::new();
        if cfg.source_structure {
            out.extend(mlc::structure_candidates(ctx, cfg));
        }
        if cfg.source_pattern {
            out.extend(mlc::pattern_candidates(ctx, cfg));
            out.extend(mlc::next_edit_candidates(ctx, cfg));
        }
        if cfg.source_lsp_snippets
            && let Some(state) = &self.lsp.completion
        {
            for item in state.items.iter().take(24) {
                if item.snippet
                    && let Some(c) = mlc::snippet_candidate(&item.label, &item.insert_text, cfg)
                {
                    out.push(c);
                }
            }
        }
        out
    }

    /// Trigger prediction. Manual invoke ignores auto-trigger gates.
    pub(in crate::app) fn mlc_trigger(&mut self, manual: bool) {
        let Some(cfg) = self.mlc_config() else {
            if manual {
                self.toast(
                    "Multi-line completions are off (preset/language) — see Completions panel",
                    ToastKind::Info,
                );
            }
            return;
        };
        let Some(ctx) = self.mlc_context(&cfg) else {
            return;
        };
        if !manual {
            let word_len = ctx
                .line_prefix
                .chars()
                .rev()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .count();
            if word_len < cfg.min_prefix_chars {
                return;
            }
        }
        let started = Instant::now();
        self.multiline.generation += 1;
        let generation = self.multiline.generation;
        self.multiline.anchor = Some((ctx.path.clone(), ctx.line, ctx.col, ctx.revision));
        self.multiline.unavailable.clear();

        // Cache hit renders instantly (speculative prefetch payoff).
        let key = ctx.cache_key();
        let ttl = Duration::from_secs(cfg.cache_ttl_secs);
        if let Some(cached) = self.multiline.cache.get(key, ttl) {
            self.mlc_show(cached, started.elapsed(), &cfg);
            return;
        }

        // Fallback chain stage 1: deterministic, instant.
        let instant = self.mlc_instant_candidates(&ctx, &cfg);
        let ranked = mlc::rank(instant, &ctx, &cfg, &self.multiline.telemetry.history());
        if ranked.is_empty() && cfg.telemetry {
            self.multiline.telemetry.suppressed_low_confidence += 1;
        }
        self.mlc_show(ranked, started.elapsed(), &cfg);

        // Stage 2/3: model sources in background, streaming.
        let mut jobs: Vec<(Source, String, String, Option<String>)> = Vec::new();
        let agent_cfg = self.preferences.agent.clone();
        let model_id = if cfg.model.trim().is_empty() {
            agent_cfg.model.clone()
        } else {
            cfg.model.clone()
        };
        if cfg.source_local_model {
            jobs.push((
                Source::LocalModel,
                crate::provider::local_endpoint(&agent_cfg),
                model_id.clone(),
                None,
            ));
        }
        if cfg.source_ai_provider {
            if agent_cfg.uses_custom() {
                let key = crate::provider::authorization(
                    &agent_cfg,
                    &crate::provider::endpoint(&agent_cfg),
                )
                .ok()
                .flatten()
                .map(|s| s.expose().to_string());
                jobs.push((
                    Source::AiProvider,
                    crate::provider::endpoint(&agent_cfg),
                    model_id.clone(),
                    key,
                ));
            } else {
                self.multiline.unavailable =
                    "AI provider source on but no custom provider configured (Settings → Agent); local model only"
                        .into();
            }
        }
        if jobs.is_empty() {
            if self.multiline.candidates.is_empty() {
                self.multiline.unavailable =
                    "no model source enabled and no deterministic candidate — enable local model or AI provider in Settings → Multi-line completions"
                        .into();
                if manual {
                    self.toast(self.multiline.unavailable.clone(), ToastKind::Info);
                }
            }
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel::<ModelEvent>();
        self.multiline.rx = Some(rx);
        self.multiline.streaming = true;
        for (source, endpoint, model, key) in jobs {
            let tier = mlc::model_tier(&model, source == Source::AiProvider);
            let prompt = mlc::fim_prompt(&ctx, &cfg, tier);
            let tx = tx.clone();
            let budget = Duration::from_millis(cfg.latency_budget_ms.max(250));
            let (temp, top_p, max_tokens) = (
                cfg.temperature_milli as f32 / 1000.0,
                cfg.top_p_milli as f32 / 1000.0,
                cfg.max_tokens,
            );
            let revision = ctx.revision;
            std::thread::spawn(move || {
                let started = Instant::now();
                let result = stream_completion(
                    &endpoint,
                    &model,
                    key.as_deref(),
                    &prompt,
                    temp,
                    top_p,
                    max_tokens,
                    budget,
                    &mut |partial| {
                        let _ = tx.send(ModelEvent::Partial {
                            generation,
                            revision,
                            source,
                            text: partial.to_string(),
                        });
                    },
                );
                let _ = tx.send(ModelEvent::Done {
                    generation,
                    revision,
                    source,
                    result,
                    latency: started.elapsed(),
                });
            });
        }
        // Keep context for ranking model results when they land.
        self.multiline.snapshot = Some((ctx.path.clone(), ctx.prefix.clone()));
        self.multiline.pending_ctx = Some(ctx);
    }

    fn mlc_show(
        &mut self,
        candidates: Vec<Candidate>,
        latency: Duration,
        cfg: &MultilineCompletionConfig,
    ) {
        if candidates.is_empty() {
            return;
        }
        self.multiline.candidates = candidates;
        self.multiline.selected = 0;
        self.multiline.shown_at = Some(Instant::now());
        self.multiline.last_latency = latency;
        if cfg.telemetry
            && let Some(c) = self.multiline.current().cloned()
        {
            self.multiline.telemetry.record_shown(&c, latency);
        }
        self.mlc_prefetch(cfg);
    }

    /// Speculative prefetch: fill the cache for the context after
    /// accepting the first ghost line, so partial-accept re-predicts
    /// instantly.
    fn mlc_prefetch(&mut self, cfg: &MultilineCompletionConfig) {
        let Some(current) = self.multiline.current().cloned() else {
            return;
        };
        let Some(mut ctx) = self.mlc_context(cfg) else {
            return;
        };
        let (line, _) = mlc::accept_slice(&current.text, Accept::Line);
        ctx.prefix.push_str(&line);
        ctx.line_prefix = line.trim_end_matches('\n').to_string();
        ctx.line += line.matches('\n').count();
        let key = ctx.cache_key();
        let instant = self.mlc_instant_candidates(&ctx, cfg);
        let ranked = mlc::rank(instant, &ctx, cfg, &self.multiline.telemetry.history());
        if !ranked.is_empty() {
            self.multiline.cache.put(key, ranked, cfg.cache_entries);
        }
    }

    /// Poll debounce + model channel. True when the frame changed.
    pub(in crate::app) fn mlc_poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(due) = self.multiline.due
            && Instant::now() >= due
        {
            self.multiline.due = None;
            self.mlc_trigger(false);
            changed = true;
        }
        let events: Vec<ModelEvent> = match &self.multiline.rx {
            Some(rx) => rx.try_iter().collect(),
            None => Vec::new(),
        };
        for event in events {
            changed = true;
            match event {
                ModelEvent::Partial {
                    generation,
                    revision,
                    source,
                    text,
                } => {
                    if generation != self.multiline.generation || !self.mlc_anchor_current(revision)
                    {
                        continue;
                    }
                    if let (Some(cfg), Some(ctx)) =
                        (self.mlc_config(), self.multiline.pending_ctx.clone())
                        && let Some(clean) = mlc::clean_model_output(&text, &ctx, &cfg)
                    {
                        // Streaming render: only ever extend the ghost
                        // (no flicker/jump while tokens arrive).
                        let existing = self
                            .multiline
                            .candidates
                            .iter()
                            .find(|c| c.source == source)
                            .map(|c| c.text.clone());
                        if existing
                            .as_ref()
                            .is_none_or(|e| clean.starts_with(e.as_str()) || clean.len() > e.len())
                        {
                            self.mlc_merge_model(source, clean, &ctx, &cfg, Duration::ZERO);
                        }
                    }
                }
                ModelEvent::Done {
                    generation,
                    revision,
                    source,
                    result,
                    latency,
                } => {
                    if generation != self.multiline.generation {
                        continue;
                    }
                    self.multiline.streaming = false;
                    self.multiline.last_latency = latency;
                    match result {
                        Ok(text) if self.mlc_anchor_current(revision) => {
                            if let (Some(cfg), Some(ctx)) =
                                (self.mlc_config(), self.multiline.pending_ctx.clone())
                            {
                                match mlc::clean_model_output(&text, &ctx, &cfg) {
                                    Some(clean) => {
                                        self.mlc_merge_model(source, clean, &ctx, &cfg, latency)
                                    }
                                    None => {
                                        self.multiline.unavailable = format!(
                                            "{} returned nothing usable (empty/stop-cut); deterministic candidates stand",
                                            source.label()
                                        );
                                    }
                                }
                            }
                        }
                        Ok(_) => {} // stale: caret moved, discard silently
                        Err(e) => {
                            self.multiline.unavailable = format!(
                                "{} unavailable: {e}. Deterministic candidates still work; check the model in Settings → Agent / Multi-line completions",
                                source.label()
                            );
                            if self.multiline.telemetry.last_unavailable.is_empty() {
                                self.multiline.telemetry.last_unavailable =
                                    self.multiline.unavailable.clone();
                            }
                            // Latency degrade: single-line deterministic.
                            if let Some(cfg) = self.mlc_config()
                                && cfg.degrade_single_line
                                && let Some(c) = self.multiline.candidates.first_mut()
                            {
                                c.text = c.text.lines().next().unwrap_or("").to_string();
                            }
                        }
                    }
                }
            }
        }
        changed
    }

    fn mlc_anchor_current(&self, revision: u64) -> bool {
        match (&self.multiline.anchor, self.editor()) {
            (Some((path, line, col, rev)), Some(e)) => {
                *rev == revision
                    && e.cursor() == (*line, *col)
                    && e.doc
                        .path
                        .as_ref()
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_default()
                        == *path
            }
            _ => false,
        }
    }

    fn mlc_merge_model(
        &mut self,
        source: Source,
        text: String,
        ctx: &Context,
        cfg: &MultilineCompletionConfig,
        latency: Duration,
    ) {
        let mut all = self.multiline.candidates.clone();
        all.retain(|c| c.source != source);
        all.push(Candidate {
            text,
            source,
            confidence: 0,
            grounding: 0.0,
            label: format!("{} FIM completion", source.label()),
        });
        let ranked = mlc::rank(all, ctx, cfg, &self.multiline.telemetry.history());
        if ranked.is_empty() {
            if cfg.telemetry {
                self.multiline.telemetry.suppressed_low_confidence += 1;
            }
            self.multiline.unavailable = format!(
                "{} candidate suppressed below {}% confidence (grounding/balance gates) — showing nothing beats a wrong block",
                source.label(),
                cfg.min_confidence
            );
            return;
        }
        let key = ctx.cache_key();
        self.multiline
            .cache
            .put(key, ranked.clone(), cfg.cache_entries);
        self.mlc_show(ranked, latency, cfg);
    }

    /// After typing: consume matching ghost prefix, record edit
    /// trajectory, arm the debounce.
    pub(in crate::app) fn mlc_after_type(&mut self, typed: Option<char>) {
        // Edit-trajectory capture: token replacement vs last snapshot.
        if let Some(e) = self.editor() {
            let (line, _) = e.cursor();
            let text = e.doc.line_str(line);
            let path = e
                .doc
                .path
                .as_ref()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            if let Some((old_path, old_text)) = self.multiline.snapshot.clone()
                && old_path == path
                && old_text != text
            {
                let old_ids = mlc::identifiers_in(&old_text);
                let new_ids = mlc::identifiers_in(&text);
                let removed: Vec<&String> =
                    old_ids.iter().filter(|i| !new_ids.contains(i)).collect();
                let added: Vec<&String> = new_ids.iter().filter(|i| !old_ids.contains(i)).collect();
                if removed.len() == 1 && added.len() == 1 {
                    self.multiline
                        .recent_edits
                        .insert(0, (removed[0].clone(), added[0].clone()));
                    self.multiline.recent_edits.truncate(12);
                }
            }
            self.multiline.snapshot = Some((path, text));
        }
        // Typing the ghost's next char consumes it instead of killing it.
        if let (Some(c), Some(current)) = (typed, self.multiline.current().cloned()) {
            if current.text.starts_with(c) {
                let rest = current.text[c.len_utf8()..].to_string();
                if rest.trim().is_empty() {
                    self.multiline.clear();
                } else if let Some(cand) =
                    self.multiline.candidates.get_mut(self.multiline.selected)
                {
                    cand.text = rest;
                    if let Some((_, line, col, _)) = &mut self.multiline.anchor {
                        *col += 1;
                        let _ = line;
                    }
                }
                return;
            }
            self.multiline.clear();
            self.multiline.generation += 1; // cancel in-flight
            self.multiline.streaming = false;
        }
        let Some(cfg) = self.mlc_config() else {
            return;
        };
        if !cfg.auto_trigger {
            return;
        }
        let arm = match typed {
            Some(c) => {
                cfg.trigger_chars.contains(c) || c.is_alphanumeric() || c == '_' || c == '\n'
            }
            None => true,
        };
        if arm {
            self.multiline.due = Some(Instant::now() + Duration::from_millis(cfg.trigger_delay_ms));
        }
    }

    /// Key handling while a ghost is visible. Returns true if handled.
    pub(in crate::app) fn mlc_key(
        &mut self,
        code: KeyCode,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> bool {
        let Some(cfg) = self.mlc_config() else {
            return false;
        };
        let key_name = match code {
            KeyCode::Tab => "tab".to_string(),
            KeyCode::Enter => "enter".to_string(),
            KeyCode::Esc => "esc".to_string(),
            KeyCode::Right => "right".to_string(),
            KeyCode::Left => "left".to_string(),
            KeyCode::Char(c) => c.to_ascii_lowercase().to_string(),
            _ => return false,
        };
        let matches = |spec: &str| -> bool {
            mlc::parse_key_spec(spec).is_some_and(|(c, a, s, k)| {
                c == ctrl && a == alt && (s == shift || k == "tab") && k == key_name
            })
        };
        if matches(&cfg.key_invoke) {
            self.mlc_trigger(true);
            return true;
        }
        if !self.multiline.visible() {
            return false;
        }
        // LSP popup wins Tab/Enter/Esc while it is open.
        if self.lsp.completion.is_some()
            && matches!(code, KeyCode::Tab | KeyCode::Enter | KeyCode::Esc)
        {
            return false;
        }
        if matches(&cfg.key_accept_block) {
            self.mlc_accept(Accept::Block);
        } else if matches(&cfg.key_accept_line) {
            self.mlc_accept(Accept::Line);
        } else if matches(&cfg.key_accept_word) {
            self.mlc_accept(Accept::Word);
        } else if matches(&cfg.key_accept_all) {
            self.mlc_accept(Accept::All);
        } else if matches(&cfg.key_next) {
            self.mlc_cycle(true);
        } else if matches(&cfg.key_prev) {
            self.mlc_cycle(false);
        } else if matches(&cfg.key_dismiss) {
            self.multiline.telemetry.dismissed += 1;
            self.multiline.clear();
            self.multiline.generation += 1;
            self.multiline.streaming = false;
        } else {
            return false;
        }
        true
    }

    pub(in crate::app) fn mlc_cycle(&mut self, forward: bool) {
        let n = self.multiline.candidates.len();
        if n < 2 {
            return;
        }
        self.multiline.selected = if forward {
            (self.multiline.selected + 1) % n
        } else {
            (self.multiline.selected + n - 1) % n
        };
    }

    pub(in crate::app) fn mlc_accept(&mut self, how: Accept) {
        let Some(current) = self.multiline.current().cloned() else {
            return;
        };
        let (slice, rest) = mlc::accept_slice(&current.text, how);
        if slice.is_empty() {
            return;
        }
        // One undo step for the whole accepted slice (insert_text is a
        // single EditKind::Other transaction).
        if let Some(e) = self.editor_mut() {
            e.insert_text(&slice);
            e.scroll_into_view();
        }
        self.multiline.telemetry.record_accepted(current.source);
        self.multiline
            .recent_edits
            .insert(0, (String::new(), slice.trim().to_string()));
        self.multiline.recent_edits.truncate(12);
        if rest.trim().is_empty() {
            self.multiline.clear();
            // Immediately re-predict from the accepted text.
            if let Some(cfg) = self.mlc_config()
                && cfg.auto_trigger
            {
                self.multiline.due =
                    Some(Instant::now() + Duration::from_millis(cfg.trigger_delay_ms / 2));
            }
        } else {
            // Remainder stays as ghost at the new caret.
            if let Some(cand) = self.multiline.candidates.get_mut(self.multiline.selected) {
                cand.text = rest;
            }
            if let Some(e) = self.editor() {
                let (line, col) = e.cursor();
                if let Some(anchor) = &mut self.multiline.anchor {
                    anchor.1 = line;
                    anchor.2 = col;
                }
            }
        }
        if let Some(path) = self.editor().and_then(|e| e.doc.path.clone()) {
            self.lsp_flush_change(&path, true);
        }
    }

    pub(in crate::app) fn mlc_dismiss(&mut self) {
        self.multiline.telemetry.dismissed += 1;
        self.multiline.clear();
        self.multiline.generation += 1;
        self.multiline.streaming = false;
    }

    /// Cycle preset off -> conservative -> balanced -> aggressive ->
    /// local-only -> ai-max, saving settings.
    pub(in crate::app) fn mlc_cycle_preset(&mut self) {
        let current = self.preferences.intellisense.multiline.preset.clone();
        let order = MultilineCompletionConfig::PRESETS;
        let next = order
            .iter()
            .position(|p| *p == current)
            .map(|i| order[(i + 1) % order.len()])
            .unwrap_or("balanced");
        self.preferences.intellisense.multiline.apply_preset(next);
        self.multiline.clear();
        match self.preferences.save(&self.explorer.root) {
            Ok(()) => self.toast(
                format!("Multi-line completions preset: {next}"),
                ToastKind::Success,
            ),
            Err(e) => self.toast(
                format!("Preset {next} (not saved: {e:#})"),
                ToastKind::Error,
            ),
        }
    }

    /// Completions panel: telemetry, config summary, model tier and
    /// viability guidance (why nothing showed / what improves it).
    pub(in crate::app) fn mlc_panel(&mut self) {
        let cfg = self.preferences.intellisense.multiline.clone();
        let agent_cfg = &self.preferences.agent;
        let model_id = if cfg.model.trim().is_empty() {
            agent_cfg.model.clone()
        } else {
            cfg.model.clone()
        };
        let tier = mlc::model_tier(&model_id, cfg.source_ai_provider && agent_cfg.uses_custom());
        let mut rows: Vec<(String, String, String)> = Vec::new();
        let mut row = |label: String, hint: String| rows.push((label, hint, String::new()));
        row(
            format!("Preset: {} (enabled {}, auto-trigger {})", cfg.preset, cfg.enabled, cfg.auto_trigger),
            "Cycle with 'Completions: Cycle Preset'; every knob in Settings → Multi-line completions".into(),
        );
        row(
            format!("Model: {model_id} — tier {}", tier.label()),
            tier.upgrade_hint()
                .unwrap_or("tier is strong; viability now rides on context + suppression")
                .into(),
        );
        row(
            format!(
                "Sources: local {} · provider {} · LSP snippets {} · structure {} · pattern/next-edit {}",
                cfg.source_local_model,
                cfg.source_ai_provider,
                cfg.source_lsp_snippets,
                cfg.source_structure,
                cfg.source_pattern
            ),
            format!(
                "weights {}/{}/{}/{}/{} · max {} lines/{} chars · confidence floor {}%",
                cfg.weight_local_model,
                cfg.weight_ai_provider,
                cfg.weight_lsp_snippets,
                cfg.weight_structure,
                cfg.weight_pattern,
                cfg.max_lines,
                cfg.max_chars,
                cfg.min_confidence
            ),
        );
        row(
            format!(
                "Keys: invoke {} · accept {} · line {} · block {} · word {} · next {} · prev {} · dismiss {}",
                cfg.key_invoke,
                cfg.key_accept_all,
                cfg.key_accept_line,
                cfg.key_accept_block,
                cfg.key_accept_word,
                cfg.key_next,
                cfg.key_prev,
                cfg.key_dismiss
            ),
            "Rebind in Settings → Multi-line completions (key_* fields)".into(),
        );
        for line in self.multiline.telemetry.summary_lines() {
            row(line, "real counted telemetry, this session".into());
        }
        row(
            format!(
                "Cache: {} hits / {} misses ({} entries max, {}s TTL)",
                self.multiline.cache.hits,
                self.multiline.cache.misses,
                cfg.cache_entries,
                cfg.cache_ttl_secs
            ),
            "speculative prefetch fills the post-accept context".into(),
        );
        if !self.multiline.unavailable.is_empty() {
            row(
                format!("Why nothing showed: {}", self.multiline.unavailable),
                "viability guidance — fix the named cause".into(),
            );
        }
        if let Some(hint) = tier.upgrade_hint() {
            row("Raise viability".into(), hint.into());
        }
        row(
            "Offline eval".into(),
            "python3 tools/completion-eval.py --help — held-out replay scoring per preset/source"
                .into(),
        );
        self.open_list(ListKind::Info, rows);
    }
}

fn merge_json(base: &mut Value, overlay: Value) {
    match (base, overlay) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                merge_json(b.entry(k).or_insert(Value::Null), v);
            }
        }
        (b, o) => *b = o,
    }
}

/// Streaming OpenAI-compatible chat completion for FIM prompts.
/// Calls `on_partial` with accumulated text as tokens arrive; hard
/// latency budget via per-call timeout; redirects never followed.
#[allow(clippy::too_many_arguments)]
fn stream_completion(
    endpoint: &str,
    model: &str,
    key: Option<&str>,
    prompt: &str,
    temperature: f32,
    top_p: f32,
    max_tokens: u32,
    budget: Duration,
    on_partial: &mut dyn FnMut(&str),
) -> Result<String, String> {
    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(2)))
        .timeout_per_call(Some(budget))
        .max_idle_connections(0)
        .build()
        .new_agent();
    let body = json!({
        "model": model,
        "messages": [{"role": "user", "content": prompt}],
        "temperature": temperature,
        "top_p": top_p,
        "max_tokens": max_tokens,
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
        let _ = std::io::Read::read_to_string(&mut std::io::Read::take(&mut reader, 4096), &mut text);
        return Err(format!(
            "HTTP {status}: {}",
            text.chars().take(200).collect::<String>()
        ));
    }
    use std::io::BufRead;
    let mut accumulated = String::new();
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => {
                if accumulated.is_empty() {
                    return Err(e.to_string());
                }
                break;
            }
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
            {
                accumulated.push_str(delta);
                on_partial(&accumulated);
            }
        } else if line.starts_with('{') {
            // Non-streaming JSON despite stream:true.
            if let Ok(value) = serde_json::from_str::<Value>(line)
                && let Some(content) = value
                    .pointer("/choices/0/message/content")
                    .and_then(Value::as_str)
            {
                accumulated.push_str(content);
            }
        }
    }
    Ok(accumulated)
}
