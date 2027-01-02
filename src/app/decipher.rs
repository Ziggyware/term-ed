//! App methods: decipher (split from app.rs by cohesion).

use super::*;

impl App {
    // ---- UE round 19: AI improvements only (UE-361..UE-380) ----

    /// Live deterministic signals shared by the research systems:
    /// (changed paths, diagnostic count on the active file).
    pub(in crate::app) fn ai_live_signals(&self) -> (Vec<String>, usize) {
        let root = self.explorer.root.clone();
        let changed = crate::core::scm::status(&root)
            .map(|s| s.entries.iter().map(|e| e.path.clone()).collect())
            .unwrap_or_default();
        let diagnostics = self
            .editor()
            .and_then(|e| e.doc.path.clone())
            .map(|path| self.lsp.diagnostics_for(&path).len())
            .unwrap_or(0);
        (changed, diagnostics)
    }

    // ---- UE round 31: AI improvements only (UE-601..UE-620) ----
    pub(in crate::app) fn ai_decipher_spectrum_list(&mut self) {
        // UE-601 (round 39): spectrum-driven rank choice over the
        // live buffer, source named; no fixed rank, no static input.
        let (text, _, _) = self.decipher_buffer();
        let source = self
            .editor()
            .and_then(|e| e.doc.path.clone())
            .map(|path| crate::search::relative(&self.explorer.root, &path))
            .unwrap_or_else(|| "untitled buffer".to_string());
        self.open_ai_lines(
            "📈 Decipher Rank-k Spectrum",
            "singular spectrum, energy share, knee and residual — live from buffer",
            crate::core::ai_live_r39_sentinel::decipher_spectrum_lines_live(&text, &source),
        );
    }

    pub(in crate::app) fn ai_decipher_boundaries_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🧭 Decipher Semantic Boundaries",
            "entropy change-points with per-boundary confidence — live from buffer",
            crate::core::ai_sentinel::decipher_boundary_lines(&text),
        );
    }

    // ---- Universal Structure Decipher (Michael-ordered 2026-12-31) ----
    pub(in crate::app) fn decipher_buffer(&self) -> (String, usize, usize) {
        match self.editor() {
            Some(e) => {
                let text: String = e.doc.rope.to_string().chars().take(2_000_000).collect();
                (text, e.scroll_line, e.view_height.max(1))
            }
            None => (String::new(), 0, 40),
        }
    }

    pub(in crate::app) fn ai_decipher_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let root = self.explorer.root.clone();
        let settings = crate::core::ai_decipher_r41::settings(&root);
        let source = self.decipher_rel_path();
        self.open_ai_lines(
            "🔮 Universal structure decipher",
            "all data the same; structure discovered mathematically",
            crate::core::ai_decipher_r41::decipher_analysis_lines(&text, &source, &settings),
        );
    }

    pub(in crate::app) fn ai_decipher_sequences_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🧬 Deciphered sequences",
            "delimiter, repetition and entropy sequences by MDL importance",
            crate::core::ai_decipher::sequence_lines(&text),
        );
    }

    pub(in crate::app) fn ai_decipher_anomalies_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🎯 Decipher anomaly windows",
            "the span far from everything around it",
            crate::core::ai_decipher::anomaly_evidence_lines(&text),
        );
    }

    pub(in crate::app) fn ai_semantic_scroll_list(&mut self) {
        // Round 41: start a real semantic fling from the cursor;
        // rationale list stays as the explanation surface.
        let (text, line, viewport) = self.decipher_buffer();
        let root = self.explorer.root.clone();
        let settings = crate::core::ai_decipher_r41::settings(&root);
        match crate::core::ai_decipher_r41::begin_semantic_fling(
            &text, line, 240.0, viewport, &settings,
        ) {
            Some(landing) => self.toast(
                format!("Semantic fling landing at line {}", landing + 1),
                ToastKind::Info,
            ),
            None => self.toast(
                "Semantic scroll disabled or already at a boundary",
                ToastKind::Info,
            ),
        }
        self.open_ai_lines(
            "🛬 Semantic scroll landing",
            "flings land at sequence ends, not where physics dies",
            crate::core::ai_decipher::landing_rationale_lines(&text, line, viewport),
        );
    }

    pub(in crate::app) fn ai_silhouette_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "👤 Silhouette streaming preview",
            "rough shape instantly, progressive sharpening",
            crate::core::ai_decipher::annotated_silhouette_lines(&text, line),
        );
    }

    pub(in crate::app) fn ai_where_to_look_list(&mut self) {
        let (text, line, viewport) = self.decipher_buffer();
        self.open_ai_lines(
            "🧭 Where to look first",
            "orientation, hotspots, duplicates, agent context — no setup",
            crate::core::ai_decipher::qol_lines(&text, line, viewport),
        );
    }

    pub(in crate::app) fn ai_next_important(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        if let Some((target, _why)) = crate::core::ai_decipher::next_important(&text, line) {
            if let Some(e) = self.editor_mut() {
                e.goto_line(target);
            }
        }
    }

    pub(in crate::app) fn ai_decipher_features_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "✨ Chapters, focus tunnel, architecture",
            "next important thing, stale comments, predicted next section",
            crate::core::ai_decipher::feature_lines(&text, line),
        );
    }

    pub(in crate::app) fn ai_architecture_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🏛 Auto-generated architecture",
            "living diagram from coupling; nodes are jump targets",
            crate::core::ai_decipher::architecture_diagram_lines(&text),
        );
    }

    pub(in crate::app) fn ai_predict_next_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "👻 Predictive next block",
            "ghost-completed from the buffer's own structure",
            crate::core::ai_decipher::predictive_ghost_block(&text, line),
        );
    }

    pub(in crate::app) fn ai_why_cluster_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        let root = self.explorer.root.clone();
        let blame = self
            .editor()
            .and_then(|e| e.doc.path.clone())
            .and_then(|path| {
                let rel = crate::search::relative(&root, &path);
                crate::core::scm::blame_line(&root, &rel, line + 1).ok()
            });
        let commits = crate::core::scm::log(&root, 8).unwrap_or_default();
        self.open_ai_lines(
            "🕰 Why does this exist",
            "structure evidence traced through git history",
            crate::core::ai_decipher::why_cluster_lines(&text, line, blame.as_deref(), &commits),
        );
    }

    pub(in crate::app) fn ai_terrain_map_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🗺 Living document map",
            "terrain of meaning",
            crate::core::ai_decipher::terrain_map_lines(&text),
        );
    }

    pub(in crate::app) fn ai_weather_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🌦 Codebase weather",
            "where breakage storms form",
            crate::core::ai_decipher::weather_lines(&text),
        );
    }

    pub(in crate::app) fn ai_tour_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🧭 Codebase tour",
            "guided path through what matters",
            crate::core::ai_decipher::tour_lines(&text),
        );
    }

    pub(in crate::app) fn ai_doppelganger_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "👥 Doppelganger detector",
            "same job, different words",
            crate::core::ai_decipher::doppelganger_lines(&text),
        );
    }

    pub(in crate::app) fn ai_knowledge_debt_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "📚 Knowledge debt",
            "important and undocumented, priced",
            crate::core::ai_decipher::knowledge_debt_lines(&text),
        );
    }

    pub(in crate::app) fn ai_drift_alarm_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🚨 Architecture drift alarm",
            "unexpected coupling glows",
            crate::core::ai_decipher::drift_alarm_lines(&text),
        );
    }

    pub(in crate::app) fn ai_meaning_review_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🔍 Meaning-based review",
            "walk clusters, coverage proven",
            crate::core::ai_decipher::meaning_review_lines(&text),
        );
    }

    pub(in crate::app) fn ai_swarm_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.agent_roster_seed();
        let (key, version) = self.decipher_key_version();
        let root = self.explorer.root.clone();
        let settings = crate::core::ai_decipher_r41::settings(&root);
        let rel = self.decipher_rel_path();
        let cursor = self.decipher_cursor_line();
        let ledger = self.edit_ledger_store().clone();
        match crate::core::ai_decipher_r41::refresh_swarm_view(
            &key, version, &text, cursor, "", &rel, &self.agent_roster, &ledger, &settings,
        ) {
            Some(live) => self.open_ai_lines(
                "🐝 Swarm territories",
                "live roster + open transactions",
                live.lines(),
            ),
            None => self.toast("Decipher disabled in settings", ToastKind::Info),
        }
    }

    pub(in crate::app) fn ai_outline_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🧭 Outline",
            "any file, jump by section",
            crate::core::ai_decipher::outline_lines(&text),
        );
    }

    pub(in crate::app) fn ai_fold_repeats_list(&mut self) {
        // Round 41: actually fold/unfold duplicate meaning in the
        // paint path; turning off keeps the explanatory list.
        let (text, _, _) = self.decipher_buffer();
        let root = self.explorer.root.clone();
        let settings = crate::core::ai_decipher_r41::settings(&root);
        let (key, version) = self.decipher_key_version();
        let (active, hidden, folds) =
            crate::core::ai_decipher_r41::toggle_duplicate_folds(&key, version, &text, &settings);
        if active {
            self.toast(
                format!("Folded {folds} duplicate span(s), {hidden} line(s) hidden"),
                ToastKind::Success,
            );
        } else {
            self.toast("Duplicate folds off", ToastKind::Info);
            self.open_ai_lines(
                "📁 Fold all repeats",
                "read each idea once",
                crate::core::ai_decipher::fold_repeats_lines(&text),
            );
        }
    }

    pub(in crate::app) fn ai_reading_mode_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "📖 Reading mode",
            "boilerplate dimmed, signal full",
            crate::core::ai_decipher::reading_mode_lines(&text),
        );
    }

    pub(in crate::app) fn ai_context_meter_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🎛 AI context meter",
            "what the agent sees, what is missing",
            crate::core::ai_decipher::context_meter_lines(&text),
        );
    }

    pub(in crate::app) fn ai_teleport_list(&mut self) {
        // Round 41: teleport to the saved place anchor when one
        // exists; otherwise the old next-relevant-place list.
        let (text, line, _) = self.decipher_buffer();
        let root = self.explorer.root.clone();
        let settings = crate::core::ai_decipher_r41::settings(&root);
        let path = self
            .editor()
            .and_then(|e| e.doc.path.clone())
            .map(|p| crate::search::relative(&root, &p))
            .unwrap_or_else(|| "untitled".to_string());
        match crate::core::ai_decipher_r41::teleport_to_place_anchor(&root, &path, &text, &settings)
        {
            Ok(Some(restored)) => {
                if let Some(e) = self.editor_mut() {
                    e.goto_line(restored.line);
                }
                self.toast(
                    format!(
                        "Teleported to place anchor line {} (match {:.2})",
                        restored.line + 1,
                        restored.similarity
                    ),
                    ToastKind::Success,
                );
            }
            _ => {
                self.open_ai_lines(
                    "🌀 Semantic teleport",
                    "next relevant place",
                    crate::core::ai_decipher::teleport_lines(&text, line),
                );
            }
        }
    }

    pub(in crate::app) fn ai_change_preview_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🔮 Change preview",
            "coupled spans that may break",
            crate::core::ai_decipher::change_preview_lines(&text, line),
        );
    }

    // ---- UE round 41 integration: decipher ops / r41 / views ----
    pub(in crate::app) fn decipher_docs(&self) -> Vec<(String, String)> {
        self.editors
            .iter()
            .map(|e| {
                let name = e
                    .doc
                    .path
                    .as_ref()
                    .map(|p| crate::search::relative(&self.explorer.root, p))
                    .unwrap_or_else(|| e.doc.name());
                let text: String = e.doc.rope.to_string().chars().take(2_000_000).collect();
                (name, text)
            })
            .collect()
    }

    fn decipher_key_version(&self) -> (String, u64) {
        match self.editor() {
            Some(e) => (
                e.doc
                    .path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "untitled".to_string()),
                e.doc.version,
            ),
            None => ("untitled".to_string(), 0),
        }
    }

    fn decipher_cursor_line(&self) -> usize {
        self.editor().map(|e| e.cursor().0).unwrap_or(0)
    }

    fn decipher_saved_text(&self) -> String {
        self.editor()
            .map(|e| e.doc.saved_text.clone())
            .unwrap_or_default()
    }

    // ---- Round 42 execution helpers (ops 1-15 actually act) ----

    fn decipher_rel_path(&self) -> String {
        let root = self.explorer.root.clone();
        self.editor()
            .and_then(|e| e.doc.path.clone())
            .map(|p| crate::search::relative(&root, &p))
            .unwrap_or_else(|| "untitled".to_string())
    }

    /// Jump to a decipher target: activate/open its file when it
    /// names another document, then goto the line. Returns the
    /// human label landed on.
    fn decipher_jump(&mut self, target: &crate::core::ai_decipher_ops_r41::JumpTarget) -> String {
        if let Some(path) = &target.path {
            let root = self.explorer.root.clone();
            let existing = self.editors.iter().position(|e| {
                e.doc
                    .path
                    .as_ref()
                    .is_some_and(|p| crate::search::relative(&root, p) == *path)
            });
            match existing {
                Some(i) => self.active = i,
                None => {
                    let full = root.join(path);
                    if full.exists() {
                        self.open_file(&full);
                    }
                }
            }
        }
        if let Some(e) = self.editor_mut() {
            e.goto_line(target.line);
        }
        self.focus = Focus::Editor;
        format!(
            "{}:{}",
            target
                .path
                .clone()
                .unwrap_or_else(|| self.decipher_rel_path()),
            target.line + 1
        )
    }

    /// Select whole lines `a..=b` in the active editor and scroll
    /// the start into view.
    fn decipher_select_lines(&mut self, a: usize, b: usize) {
        if let Some(e) = self.editor_mut() {
            let total = e.doc.len_lines();
            if total == 0 {
                return;
            }
            let a = a.min(total - 1);
            let b = b.min(total - 1).max(a);
            e.goto_line(a);
            let start = e.doc.line_start(a);
            let end = if b + 1 < total {
                e.doc.line_start(b + 1)
            } else {
                e.doc.rope.len_chars()
            };
            e.sel = Selection::new(start, end);
        }
        self.focus = Focus::Editor;
    }

    /// Append a block to the agent input (prompt-feed). Nothing is
    /// sent; the user reviews and presses Enter themselves.
    fn decipher_feed_agent(&mut self, block: &str) {
        if !self.agent.input.is_empty() && !self.agent.input.ends_with('\n') {
            self.agent.input.push('\n');
        }
        self.agent.input.push_str(block);
        if !block.ends_with('\n') {
            self.agent.input.push('\n');
        }
        self.agent.cursor = self.agent.input.chars().count();
        self.show_agent = true;
    }

    pub(in crate::app) fn ai_decipher_teleport_ops_list(&mut self) {
        // Op 1 execution: jump to the best same-meaning window,
        // across open files; panel explains the ranking.
        let docs = self.decipher_docs();
        let from = self.active.min(docs.len().saturating_sub(1));
        let line = self.decipher_cursor_line();
        let report = crate::core::ai_decipher_ops_r41::semantic_teleport(&docs, from, line, 12);
        let mut lines = report.lines.clone();
        match report.targets.first() {
            Some(target) => {
                let landed = self.decipher_jump(target);
                lines.insert(
                    0,
                    format!("Executed: teleported to {landed} (sim {:.2})", target.score),
                );
                self.toast(format!("Semantic teleport → {landed}"), ToastKind::Success);
            }
            None => self.toast("Semantic teleport: no target window", ToastKind::Info),
        }
        self.open_ai_lines(
            "🌀 Decipher semantic teleport",
            "jumped to the next place about the same thing",
            lines,
        );
    }

    pub(in crate::app) fn ai_decipher_fold_any_list(&mut self) {
        // Op 2 execution: fold discovered sequences for real.
        // Cursor on/inside a collapsed fold expands that fold in
        // place; otherwise the command toggles all structure folds.
        // Headers mirror into the indent FoldState so existing
        // paint folds indent-region headers today; the core hidden
        // set (structure_hidden_lines) covers the rest once paint
        // unions it (coordinator wiring).
        let (text, _, _) = self.decipher_buffer();
        let (key, version) = self.decipher_key_version();
        let cursor = self.decipher_cursor_line();
        let mut lines = crate::core::ai_decipher_ops_r41::structure_folds(&text).lines;
        if crate::core::ai_decipher_ops_r41::structure_folds_active() {
            if let Some(header) =
                crate::core::ai_decipher_ops_r41::expand_structure_fold_at(&key, version, cursor)
            {
                if let Some(state) = self.fold_state_mut() {
                    state.unfold(header);
                }
                lines.insert(
                    0,
                    format!("Executed: expanded structure fold at L{}", header + 1),
                );
                self.toast(
                    format!("Expanded structure fold at line {}", header + 1),
                    ToastKind::Success,
                );
                self.open_ai_lines("📁 Decipher structure folds", "expand in place", lines);
                return;
            }
        }
        let mirrored_before =
            crate::core::ai_decipher_ops_r41::structure_collapsed_headers(&key, version);
        let (active, hidden, folds) =
            crate::core::ai_decipher_ops_r41::toggle_structure_folds(&key, version, &text);
        if active {
            let headers =
                crate::core::ai_decipher_ops_r41::structure_collapsed_headers(&key, version);
            if let Some(state) = self.fold_state_mut() {
                for header in &headers {
                    state.fold(*header);
                }
            }
            lines.insert(
                0,
                format!("Executed: folded {folds} structure sequence(s), {hidden} line(s) hidden"),
            );
            self.toast(
                format!("Structure folds on: {folds} fold(s), {hidden} line(s) hidden"),
                ToastKind::Success,
            );
        } else {
            if let Some(state) = self.fold_state_mut() {
                for header in &mirrored_before {
                    state.unfold(*header);
                }
            }
            lines.insert(
                0,
                "Executed: structure folds off, all sequences expanded".into(),
            );
            self.toast("Structure folds off", ToastKind::Info);
        }
        self.open_ai_lines(
            "📁 Decipher structure folds",
            "folds discovered from the data itself, any file type",
            lines,
        );
    }

    pub(in crate::app) fn ai_decipher_anomaly_pins_list(&mut self) {
        // Op 3 execution: pin anomalies for the gutter and jump to
        // the next pin after the cursor (repeated runs cycle).
        let (text, _, _) = self.decipher_buffer();
        let (key, version) = self.decipher_key_version();
        let cursor = self.decipher_cursor_line();
        let report = crate::core::ai_decipher_ops_r41::pin_anomalies(&key, version, &text, 12);
        let mut lines = report.lines.clone();
        match crate::core::ai_decipher_ops_r41::next_anomaly_pin(&key, version, cursor) {
            Some(pin) => {
                self.decipher_select_lines(pin.start_line, pin.end_line);
                lines.insert(
                    0,
                    format!(
                        "Executed: {} pin(s) in gutter data; jumped to L{}-{} (anomaly {:.2})",
                        report.pins.len(),
                        pin.start_line + 1,
                        pin.end_line + 1,
                        pin.score
                    ),
                );
                self.toast(
                    format!("Anomaly pin at line {}", pin.start_line + 1),
                    ToastKind::Success,
                );
            }
            None => self.toast("Anomaly pins: nothing anomalous pinned", ToastKind::Info),
        }
        self.open_ai_lines(
            "📌 Decipher anomaly pins",
            "pinned in gutter data; jumped to next pin",
            lines,
        );
    }

    pub(in crate::app) fn ai_decipher_duplicate_collapse_list(&mut self) {
        // Op 4 execution: collapse duplicate meaning into the
        // paint-consumed duplicate folds (live settings); cursor
        // on a collapsed fold expands it in place instead.
        let (text, _, _) = self.decipher_buffer();
        let root = self.explorer.root.clone();
        let settings = crate::core::ai_decipher_r41::settings(&root);
        let (key, version) = self.decipher_key_version();
        let cursor = self.decipher_cursor_line();
        let mut lines =
            crate::core::ai_decipher_ops_r41::duplicate_collapse(&text, &settings).lines;
        if crate::core::ai_decipher_r41::folds_active()
            && crate::core::ai_decipher_r41::expand_duplicate_fold_at(&key, version, cursor)
        {
            lines.insert(
                0,
                format!("Executed: expanded duplicate fold at L{}", cursor + 1),
            );
            self.toast(
                format!("Expanded duplicate fold at line {}", cursor + 1),
                ToastKind::Success,
            );
        } else {
            let (active, hidden, folds) = crate::core::ai_decipher_r41::toggle_duplicate_folds(
                &key, version, &text, &settings,
            );
            if active {
                lines.insert(
                    0,
                    format!(
                        "Executed: collapsed {folds} duplicate span(s), {hidden} line(s) hidden; run on a badge line to expand"
                    ),
                );
                self.toast(
                    format!("Duplicate collapse on: {folds} fold(s), {hidden} line(s) hidden"),
                    ToastKind::Success,
                );
            } else {
                lines.insert(
                    0,
                    "Executed: duplicate collapse off, repeats expanded".into(),
                );
                self.toast("Duplicate collapse off", ToastKind::Info);
            }
        }
        self.open_ai_lines(
            "⧉ Decipher duplicate collapse",
            "read each idea once; expand in place on a badge line",
            lines,
        );
    }

    pub(in crate::app) fn ai_decipher_reading_terrain_list(&mut self) {
        // Op 5 execution: navigate the terrain — jump to and select
        // the next peak/valley stop after the cursor (cycles).
        let (text, _, _) = self.decipher_buffer();
        let cursor = self.decipher_cursor_line();
        let report = crate::core::ai_decipher_ops_r41::reading_terrain(&text, 16);
        let mut lines = report.lines.clone();
        match crate::core::ai_decipher_ops_r41::terrain_next_stop(&report, cursor) {
            Some(stop) => {
                self.decipher_select_lines(stop.start_line, stop.end_line);
                lines.insert(
                    0,
                    format!(
                        "Executed: terrain stop L{}-{} (elevation {:.2}, ~{:.0}s read)",
                        stop.start_line + 1,
                        stop.end_line + 1,
                        stop.elevation,
                        stop.seconds
                    ),
                );
                self.toast(
                    format!("Terrain stop at line {}", stop.start_line + 1),
                    ToastKind::Success,
                );
            }
            None => self.toast("Reading terrain: no segments", ToastKind::Info),
        }
        self.open_ai_lines(
            "🗺 Decipher reading terrain",
            "jumped to the next peak/valley stop",
            lines,
        );
    }

    pub(in crate::app) fn ai_decipher_boundary_selection_list(&mut self) {
        // Op 6 execution: set the editor selection to the next
        // discovered sequence boundary (expand; contract at the
        // outermost scale). Repeated runs walk the ladder.
        let (text, _, _) = self.decipher_buffer();
        let (start, end) = match self.editor() {
            Some(e) => (e.doc.pos(e.sel.start()).0, e.doc.pos(e.sel.end()).0),
            None => (0, 0),
        };
        let report = crate::core::ai_decipher_ops_r41::boundary_selection(&text, start, end);
        let mut lines = report.lines.clone();
        match report.expand_to.or(report.contract_to) {
            Some((a, b)) => {
                self.decipher_select_lines(a, b);
                lines.insert(
                    0,
                    format!("Executed: selection set to L{}-{}", a + 1, b + 1),
                );
                self.toast(
                    format!("Selection snapped to lines {}-{}", a + 1, b + 1),
                    ToastKind::Success,
                );
            }
            None => self.toast(
                "Boundary selection: no sequence boundary here",
                ToastKind::Info,
            ),
        }
        self.open_ai_lines(
            "🎯 Decipher boundary selection",
            "selection set to the discovered sequence boundary",
            lines,
        );
    }

    pub(in crate::app) fn ai_decipher_intent_minimap_list(&mut self) {
        // Op 8 execution: store minimap rows for click handlers and
        // jump by meaning to the next anomaly spike / cluster change.
        let (text, _, viewport) = self.decipher_buffer();
        let (key, version) = self.decipher_key_version();
        let cursor = self.decipher_cursor_line();
        let report =
            crate::core::ai_decipher_ops_r41::intent_minimap(&text, viewport.max(24), cursor);
        crate::core::ai_decipher_ops_r41::store_minimap(&key, version, &report);
        let mut lines = report.lines.clone();
        match crate::core::ai_decipher_ops_r41::minimap_next_stop(&report.rows, cursor) {
            Some(row) => {
                // Prove the click handler: row index -> landing line.
                let row_idx = report
                    .rows
                    .iter()
                    .position(|r| r.start_line == row.start_line)
                    .unwrap_or(0);
                let landing =
                    crate::core::ai_decipher_ops_r41::minimap_click(&report.rows, row_idx)
                        .unwrap_or(row.start_line);
                self.decipher_select_lines(landing, row.end_line);
                lines.insert(
                    0,
                    format!(
                        "Executed: minimap click row {} → L{} (cluster {}{})",
                        row_idx + 1,
                        landing + 1,
                        row.cluster,
                        if row.anomaly_spike {
                            ", anomaly spike"
                        } else {
                            ""
                        }
                    ),
                );
                self.toast(
                    format!("Minimap meaning stop at line {}", landing + 1),
                    ToastKind::Success,
                );
            }
            None => self.toast("Intent minimap: no rows", ToastKind::Info),
        }
        self.open_ai_lines(
            "🧭 Decipher intent minimap",
            "click-by-meaning rows stored; jumped to next meaning stop",
            lines,
        );
    }

    pub(in crate::app) fn ai_decipher_prefetch_list(&mut self) {
        // Op 9 execution: warm the prefetch cache (embeddings +
        // silhouette rows for predicted landing ranges) and prove
        // the landing line is then served from cache.
        let (text, _, viewport) = self.decipher_buffer();
        let (key, version) = self.decipher_key_version();
        let cursor = self.decipher_cursor_line();
        let report = crate::core::ai_decipher_ops_r41::predictive_prefetch(
            &text,
            cursor,
            240.0,
            viewport,
            &[cursor],
        );
        let warm =
            crate::core::ai_decipher_ops_r41::warm_prefetch_cache(&key, version, &text, &report);
        let served = crate::core::ai_decipher_ops_r41::cached_prefetch(
            &key,
            version,
            report.landing.landing_line,
        );
        let (entries, hits, misses) = crate::core::ai_decipher_ops_r41::prefetch_cache_stats();
        let mut lines = report.lines.clone();
        lines.insert(
            0,
            format!(
                "Executed: warmed {} range(s), {} line(s), ~{} bytes; landing L{} {}; cache {} entr(ies), {} hit(s), {} miss(es)",
                warm.entries,
                warm.lines,
                warm.bytes,
                report.landing.landing_line + 1,
                if served.is_some() {
                    "served from warmed cache"
                } else {
                    "not in warmed ranges"
                },
                entries,
                hits,
                misses
            ),
        );
        self.toast(
            format!(
                "Prefetch warmed {} range(s) for landing line {}",
                warm.entries,
                report.landing.landing_line + 1
            ),
            ToastKind::Success,
        );
        self.open_ai_lines(
            "🔮 Decipher predictive prefetch",
            "cache warmed for where you will land",
            lines,
        );
    }

    pub(in crate::app) fn ai_decipher_semantic_diff_list(&mut self) {
        // Op 10 execution: jump to and select the next meaning
        // change vs the saved file (cycles through changes).
        let (text, _, _) = self.decipher_buffer();
        let saved = self.decipher_saved_text();
        let cursor = self.decipher_cursor_line();
        let report = crate::core::ai_decipher_ops_r41::semantic_diff(&saved, &text);
        let mut lines = report.lines.clone();
        match crate::core::ai_decipher_ops_r41::semantic_diff_next_change(&report, cursor) {
            Some(change) => {
                let line = change.new_line.unwrap_or(0);
                self.decipher_select_lines(
                    line,
                    line + crate::core::ai_decipher_ops_r41::OP_WINDOW - 1,
                );
                lines.insert(
                    0,
                    format!(
                        "Executed: jumped to {:?} meaning change at L{} (sim {:.2})",
                        change.kind,
                        line + 1,
                        change.similarity
                    ),
                );
                self.toast(
                    format!("Semantic diff change at line {}", line + 1),
                    ToastKind::Success,
                );
            }
            None => self.toast(
                "Semantic diff: no meaning changes to jump to",
                ToastKind::Info,
            ),
        }
        self.open_ai_lines(
            "🧬 Decipher semantic diff",
            "jumped to the next meaning change vs the saved file",
            lines,
        );
    }

    pub(in crate::app) fn ai_decipher_compression_summary_list(&mut self) {
        // Op 11 execution: feed the extractive summary into the
        // agent input (prompt-feed, nothing sent) and jump to the
        // first dominant line.
        let (text, _, _) = self.decipher_buffer();
        let path = self.decipher_rel_path();
        let report = crate::core::ai_decipher_ops_r41::compression_summary(&text, 0.8, 12);
        let mut lines = report.lines.clone();
        if report.picks.is_empty() {
            self.toast(
                "Compression summary: no dominant lines yet",
                ToastKind::Info,
            );
        } else {
            let block =
                crate::core::ai_decipher_ops_r41::compression_prompt_block(&report, &text, &path);
            self.decipher_feed_agent(&block);
            let first = report.picks[0].0;
            if let Some(e) = self.editor_mut() {
                e.goto_line(first);
            }
            lines.insert(
                0,
                format!(
                    "Executed: summary fed to agent input ({} pick(s), not sent); jumped to L{}",
                    report.picks.len(),
                    first + 1
                ),
            );
            self.toast(
                "Compression summary added to agent input — review, then send",
                ToastKind::Success,
            );
        }
        self.open_ai_lines(
            "🗜 Decipher compression summary",
            "fed to agent input; jumped to first dominant line",
            lines,
        );
    }

    pub(in crate::app) fn ai_decipher_drift_list(&mut self) {
        // Op 12 execution: persist the drift observation and jump
        // to the hottest drifted window.
        let (text, _, _) = self.decipher_buffer();
        let saved = self.decipher_saved_text();
        let root = self.explorer.root.clone();
        let path = self.decipher_rel_path();
        let report = crate::core::ai_decipher_ops_r41::drift_report(&saved, &text, 0.25);
        let mut lines = report.lines.clone();
        match crate::core::ai_decipher_ops_r41::persist_drift(&root, &path, &report) {
            Ok(()) => lines.insert(
                0,
                format!(
                    "Executed: drift {:.3} persisted to .termed/{}",
                    report.drift,
                    crate::core::ai_decipher_ops_r41::DRIFT_STORE_FILE
                ),
            ),
            Err(e) => lines.insert(0, format!("Drift persist failed: {e}")),
        }
        if let Some((line, drift)) = report.hot_windows.first() {
            self.decipher_select_lines(
                *line,
                line + crate::core::ai_decipher_ops_r41::OP_WINDOW - 1,
            );
            self.toast(
                format!(
                    "{} drift {:.2} at line {}",
                    if report.flagged { "⚠" } else { "Drift" },
                    drift,
                    line + 1
                ),
                if report.flagged {
                    ToastKind::Error
                } else {
                    ToastKind::Info
                },
            );
        } else {
            self.toast(
                format!("Drift {:.3} — within tolerance, recorded", report.drift),
                ToastKind::Success,
            );
        }
        self.open_ai_lines(
            "🌊 Decipher drift",
            "persisted; jumped to hottest drifted window",
            lines,
        );
    }

    pub(in crate::app) fn ai_decipher_sequence_undo_list(&mut self) {
        // Op 13 execution: derive edit events from saved vs buffer,
        // group by discovered sequence, and undo the most recent
        // unit through the editor's own undo stack (one step,
        // itself undoable). Repeated runs walk units back.
        let (text, _, _) = self.decipher_buffer();
        let saved = self.decipher_saved_text();
        let events = crate::core::ai_decipher_ops_r41::derive_edit_events(&saved, &text);
        let report = crate::core::ai_decipher_ops_r41::sequence_undo_units(&text, &events);
        let mut lines = report.lines.clone();
        match report.units.last() {
            Some(unit) => {
                let reverted =
                    crate::core::ai_decipher_ops_r41::apply_sequence_undo(&text, &events, unit);
                if reverted == text {
                    self.toast(
                        "Sequence undo: unit already matches saved text",
                        ToastKind::Info,
                    );
                } else if self.editor().is_some_and(|e| e.doc.is_read_only()) {
                    self.toast("Sequence undo: buffer is read-only", ToastKind::Error);
                } else {
                    if let Some(e) = self.editor_mut() {
                        e.replace_document(&reverted);
                    }
                    if let Some((a, _)) = unit.sequence {
                        if let Some(e) = self.editor_mut() {
                            e.goto_line(a);
                        }
                    }
                    lines.insert(
                        0,
                        format!(
                            "Executed: undid {} ({} edit(s)); normal undo reverses this",
                            unit.label,
                            unit.edit_indices.len()
                        ),
                    );
                    self.toast(format!("Sequence undo: {}", unit.label), ToastKind::Success);
                }
            }
            None => self.toast(
                "Sequence undo: buffer matches saved file, nothing to undo",
                ToastKind::Info,
            ),
        }
        self.open_ai_lines(
            "↩ Decipher sequence undo units",
            "undid the most recent sequence unit",
            lines,
        );
    }

    pub(in crate::app) fn ai_decipher_meaning_bookmarks_list(&mut self) {
        // Op 14 execution: with bookmarks in this file, jump to the
        // next relocated one (cycles); with none, persist a meaning
        // bookmark at the cursor.
        let (text, _, _) = self.decipher_buffer();
        let root = self.explorer.root.clone();
        let path = self.decipher_rel_path();
        let cursor = self.decipher_cursor_line();
        let (bookmarks, _, _) = crate::core::ai_decipher_ops_r41::list_meaning_bookmarks(&root);
        let relocated =
            crate::core::ai_decipher_ops_r41::relocate_bookmarks(&bookmarks, &path, &text);
        let mut executed: Option<String> = None;
        if relocated.is_empty() {
            let name = self
                .symbol_under_caret()
                .map(|w| w.text)
                .filter(|w| !w.is_empty())
                .unwrap_or_else(|| format!("{path}:{}", cursor + 1));
            match crate::core::ai_decipher_ops_r41::add_meaning_bookmark(
                &root, &name, &path, &text, cursor,
            ) {
                Ok(saved) => {
                    executed = Some(format!(
                        "Executed: meaning bookmark '{}' persisted at L{} (.termed/{})",
                        saved.name,
                        saved.line + 1,
                        crate::core::ai_decipher_ops_r41::BOOKMARK_STORE_FILE
                    ));
                    self.toast(
                        format!(
                            "Meaning bookmark '{}' saved at line {}",
                            saved.name,
                            cursor + 1
                        ),
                        ToastKind::Success,
                    );
                }
                Err(e) => self.toast(format!("Bookmark save failed: {e}"), ToastKind::Error),
            }
        } else if let Some(next) =
            crate::core::ai_decipher_ops_r41::next_bookmark(&relocated, cursor)
        {
            self.decipher_select_lines(
                next.line,
                next.line + crate::core::ai_decipher_ops_r41::OP_WINDOW - 1,
            );
            executed = Some(format!(
                "Executed: jumped to bookmark '{}' relocated to L{} (moved {:+}, sim {:.2})",
                next.bookmark.name,
                next.line + 1,
                next.moved_by,
                next.similarity
            ));
            self.toast(
                format!(
                    "Bookmark '{}' at line {} (moved {:+})",
                    next.bookmark.name,
                    next.line + 1,
                    next.moved_by
                ),
                ToastKind::Success,
            );
        }
        let mut lines =
            crate::core::ai_decipher_ops_r41::meaning_bookmark_lines(&root, &path, &text);
        if let Some(line) = executed {
            lines.insert(0, line);
        }
        self.open_ai_lines(
            "🔖 Decipher meaning bookmarks",
            "jumped to next bookmark, or persisted one at the cursor",
            lines,
        );
    }

    pub(in crate::app) fn ai_decipher_structural_search_list(&mut self) {
        // Op 15 execution: jump to and select the next sequence
        // matching the shape query (cycles through hits).
        let (text, _, _) = self.decipher_buffer();
        let cursor = self.decipher_cursor_line();
        let query = crate::core::ai_decipher_ops_r41::parse_structural_query(
            "long repeated anomalous sequences",
        );
        let report = crate::core::ai_decipher_ops_r41::structural_search(&text, &query);
        let mut lines = report.lines.clone();
        match crate::core::ai_decipher_ops_r41::structural_next_hit(&report, cursor) {
            Some(hit) => {
                self.decipher_select_lines(hit.start_line, hit.end_line);
                lines.insert(
                    0,
                    format!(
                        "Executed: selected structural hit L{}-{} ({} repeats {}, anomaly {:.2})",
                        hit.start_line + 1,
                        hit.end_line + 1,
                        hit.kind,
                        hit.repeats,
                        hit.anomaly_score
                    ),
                );
                self.toast(
                    format!(
                        "Structural hit lines {}-{} selected",
                        hit.start_line + 1,
                        hit.end_line + 1
                    ),
                    ToastKind::Success,
                );
            }
            None => self.toast(
                "Structural search: no sequence matches that shape",
                ToastKind::Info,
            ),
        }
        self.open_ai_lines(
            "🔎 Decipher structural search",
            "selected the next sequence matching the shape",
            lines,
        );
    }

    pub(in crate::app) fn ai_decipher_cross_file_list(&mut self) {
        // Op 7 execution: open/activate the matched file and jump
        // to the same-meaning window there.
        let docs = self.decipher_docs();
        let root = self.explorer.root.clone();
        let settings = crate::core::ai_decipher_r41::settings(&root);
        let current = self.decipher_rel_path();
        // BGE feed only when the setting asks for model embeddings:
        // it can block on the local server, hashed fallback is instant.
        let feed = settings.prefer_model_embeddings.then(|| {
            crate::core::ai_decipher_r41::BgeEmbeddingFeed::new(
                crate::provider::local_endpoint(&self.preferences.agent),
                crate::local_server::embedding_model_for(&self.preferences.agent.embedding_model),
            )
        });
        let report = crate::core::ai_decipher_ops_r41::cross_file_links_with_feed(
            &docs,
            &settings,
            feed.as_ref()
                .map(|f| f as &dyn crate::core::ai_decipher_r40::EmbeddingFeed),
        );
        let mut lines = report.lines.clone();
        match crate::core::ai_decipher_ops_r41::cross_file_open_target(&report, &current) {
            Some(target) => {
                let landed = self.decipher_jump(&target);
                lines.insert(
                    0,
                    format!(
                        "Executed: opened {landed} (same sequence, sim {:.2})",
                        target.score
                    ),
                );
                self.toast(
                    format!("Cross-file match opened at {landed}"),
                    ToastKind::Success,
                );
            }
            None => self.toast(
                "Cross-file matching: no linked window to open",
                ToastKind::Info,
            ),
        }
        self.open_ai_lines(
            "🔗 Decipher cross-file matches",
            "opened the same sequence in the other file",
            lines,
        );
    }

    pub(in crate::app) fn ai_decipher_focus_tunnel_toggle(&mut self) {
        let on = crate::core::ai_decipher_r41::toggle_focus_tunnel();
        self.toast(
            if on {
                "Focus tunnel on — meaning near the cursor stays full contrast"
            } else {
                "Focus tunnel off"
            },
            ToastKind::Info,
        );
    }

    pub(in crate::app) fn ai_decipher_place_anchor_save(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let root = self.explorer.root.clone();
        let settings = crate::core::ai_decipher_r41::settings(&root);
        let line = self.decipher_cursor_line();
        let path = self
            .editor()
            .and_then(|e| e.doc.path.clone())
            .map(|p| crate::search::relative(&root, &p))
            .unwrap_or_else(|| "untitled".to_string());
        match crate::core::ai_decipher_r41::save_place_anchor(&root, &path, &text, line, &settings)
        {
            Ok(msg) => self.toast(msg, ToastKind::Success),
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    pub(in crate::app) fn ai_decipher_cycle_duplicate(&mut self) {
        let (key, version) = self.decipher_key_version();
        let line = self.decipher_cursor_line();
        match crate::core::ai_decipher_r41::cycle_duplicate(&key, version, line) {
            Some(target) => {
                if let Some(e) = self.editor_mut() {
                    e.goto_line(target);
                }
                self.toast(
                    format!("Duplicate occurrence at line {}", target + 1),
                    ToastKind::Info,
                );
            }
            None => self.toast(
                "No duplicate fold here — run Fold All Repeats first",
                ToastKind::Info,
            ),
        }
    }

    pub(in crate::app) fn ai_decipher_settings_list(&mut self) {
        let root = self.explorer.root.clone();
        self.open_ai_lines(
            "⚙ Decipher settings",
            ".termed/decipher-settings.json",
            crate::core::ai_decipher_r41::settings_lines(&root),
        );
    }

    pub(in crate::app) fn ai_decipher_canvas_list(&mut self) {
        let (text, _, viewport) = self.decipher_buffer();
        let canvas = crate::core::ai_decipher_views_r41::build_analysis_canvas(&text);
        self.open_ai_lines(
            "📊 Decipher analysis canvas",
            "entropy, spectrum, anomaly, cluster mass, terrain",
            canvas.tui_density_lines(96, viewport.max(12)),
        );
    }

    pub(in crate::app) fn ai_predict_accept(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let line = self.decipher_cursor_line();
        let Some(mut ghost) = crate::core::ai_decipher_views_r41::predict_ghost(&text, line, 12)
        else {
            self.toast("No predicted next block here", ToastKind::Info);
            return;
        };
        let Some(plan) = ghost.accept() else {
            self.toast("Predicted block already dismissed", ToastKind::Info);
            return;
        };
        if let Some(e) = self.editor_mut() {
            e.goto_line(plan.at_line);
            e.insert_text(&plan.text);
        }
        self.toast(
            format!("Inserted predicted block at line {}", plan.at_line + 1),
            ToastKind::Success,
        );
    }

    pub(in crate::app) fn ai_self_writing_tests_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let tests = crate::core::ai_decipher_views_r41::generate_property_tests(&text);
        let mut lines = vec![format!("{} generated test(s) previewed", tests.len())];
        for t in &tests {
            lines.push(format!("{} (for {})", t.name, t.target));
            lines.extend(t.source.lines().take(8).map(|l| format!("  {l}")));
        }
        self.open_ai_lines(
            "🧪 Self-writing tests",
            "characterization tests mined from the buffer",
            lines,
        );
    }

    /// Preview-apply gate (round 42): first run previews, second
    /// run of the same command confirms and applies. Nothing
    /// auto-applies; stale previews are refused.
    fn apply_decipher_preview(
        &mut self,
        plan: crate::core::ai_decipher_views_r41::PreviewApply,
    ) {
        let (text, _, _) = self.decipher_buffer();
        match self.decipher_preview.take() {
            Some(mut pending) if pending.title == plan.title => {
                pending.confirm();
                match pending.apply(&text) {
                    Ok(new_text) => {
                        if let Some(e) = self.editor_mut() {
                            e.replace_document(&new_text);
                        }
                        self.toast(
                            format!("Applied: {}", pending.title),
                            ToastKind::Success,
                        );
                    }
                    Err(e) => self.toast(
                        format!("Preview stale, re-run: {e:?}"),
                        ToastKind::Error,
                    ),
                }
            }
            _ => {
                self.open_ai_lines(
                    "👁 Preview — run again to confirm apply",
                    "nothing applied yet",
                    plan.preview_lines(),
                );
                self.decipher_preview = Some(plan);
            }
        }
    }

    pub(in crate::app) fn ai_demonstration_apply_list(&mut self) {
        // Derive the actual single-token change vs saved text and
        // propagate to paraphrase instances through the gate.
        let (text, _, _) = self.decipher_buffer();
        let saved = self.decipher_saved_text();
        let line = self.decipher_cursor_line();
        let plan = crate::core::ai_decipher_views_r41::demonstration_preview(
            &saved, &text, line,
        );
        self.apply_decipher_preview(plan);
    }

    pub(in crate::app) fn ai_doppelganger_merge_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let edits = crate::core::ai_decipher_views_r41::merge_proposal(&text, 0);
        self.open_ai_lines(
            "👥 Doppelganger merge",
            "preview only — nothing applied",
            crate::core::ai_decipher_views_r41::span_edit_preview_lines(
                "Doppelganger merge",
                &edits,
            ),
        );
    }

    pub(in crate::app) fn ai_healing_refs_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let saved = self.decipher_saved_text();
        let name = self
            .symbol_under_caret()
            .map(|w| w.text)
            .unwrap_or_default();
        let lines = if name.is_empty() {
            vec!["Put the cursor on a name first.".to_string()]
        } else {
            crate::core::ai_decipher_views_r41::repair_references(&saved, &text, &name).lines()
        };
        self.open_ai_lines(
            "🩹 Self-healing references",
            "references follow the meaning anchor",
            lines,
        );
    }

    pub(in crate::app) fn ai_intent_reformat_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "✨ Intent-preserving reformat",
            "preview only — equivalence measured before any apply",
            crate::core::ai_decipher_views_r41::plan_intent_reformat(&text).lines(),
        );
    }

    pub(in crate::app) fn ai_cross_repo_search_list(&mut self) {
        let concept = self
            .symbol_under_caret()
            .map(|w| w.text)
            .unwrap_or_else(|| "retry backoff".to_string());
        let mut index = crate::core::workspace_index::CrossRepoIndex::default();
        if let Some(ix) = &self.workspace_index {
            index.add_repo("workspace", ix.clone());
        }
        self.open_ai_lines(
            "🌐 Cross-repo concept search",
            "meaning search across indexed repos",
            index.summary_lines(&concept, 20),
        );
    }

    pub(in crate::app) fn ai_smart_scrollbar_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🎚 Smart scrollbar",
            "boundary / anomaly / hotspot ticks with snap",
            crate::core::ai_decipher_views_r41::build_scrollbar(&text).lines(),
        );
    }

    // ---- Decipher operations 16-26 (round 42) ----
    pub(in crate::app) fn ai_decipher_op16_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let report = crate::core::ai_decipher_ops_r42::adaptive_density(&text);
        self.open_ai_lines("🗜 Decipher adaptive density", "repetitive regions compressed, unique full size", report.lines);
    }
    pub(in crate::app) fn ai_decipher_op17_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let line = self.decipher_cursor_line();
        let report = crate::core::ai_decipher_ops_r42::cross_scale_zoom(&text, line, 0.5);
        self.decipher_select_lines(report.focus_start, report.focus_end);
        self.open_ai_lines("🔭 Decipher cross-scale zoom", "chars to tensor factors; focus span selected", report.lines);
    }
    pub(in crate::app) fn ai_decipher_op18_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let report = crate::core::ai_decipher_ops_r42::provenance_by_structure(&text, 12);
        let mut lines = report.lines.clone();
        if let Some(target) = report.targets.first() {
            let landed = self.decipher_jump(target);
            lines.insert(0, format!("Executed: jumped to strongest provenance mismatch {landed}"));
        }
        self.open_ai_lines("🧾 Decipher provenance", "pasted/generated spans by signature mismatch", lines);
    }
    pub(in crate::app) fn ai_decipher_op19_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let report = crate::core::ai_decipher_ops_r42::attention_heatmap(&text, 12);
        let mut lines = report.lines.clone();
        if let Some(target) = report.hardest.first() {
            let landed = self.decipher_jump(target);
            lines.insert(0, format!("Executed: jumped to hardest span {landed}"));
        }
        self.open_ai_lines("🌡 Decipher attention heatmap", "reading difficulty by entropy + novelty", lines);
    }
    pub(in crate::app) fn ai_decipher_op20_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let line = self.decipher_cursor_line();
        let report = crate::core::ai_decipher_ops_r42::semantic_autocomplete_structure(&text, line);
        let mut lines = report.lines.clone();
        if let Some(c) = &report.completion {
            self.decipher_feed_agent(&format!(
                "Structure autocomplete suggestion (confidence {:.2}, insert after line {}):\n{}",
                c.confidence, c.insert_line + 1, c.suggestion.as_deref().unwrap_or("(no closing pattern inferred)")
            ));
            lines.insert(0, "Executed: closing-pattern suggestion fed to agent input for review (not inserted)".into());
        }
        self.open_ai_lines("🧩 Decipher structure autocomplete", "expected closing pattern for any format", lines);
    }
    pub(in crate::app) fn ai_decipher_op21_list(&mut self) {
        let docs = self.decipher_docs();
        let from = self.active.min(docs.len().saturating_sub(1));
        let report = crate::core::ai_decipher_ops_r42::concept_graph(&docs, from, 0.5, 12);
        let mut lines = report.lines.clone();
        if let Some(target) = report.neighbors.first() {
            let landed = self.decipher_jump(target);
            lines.insert(0, format!("Executed: jumped to nearest concept neighbor {landed}"));
        }
        self.open_ai_lines("🕸 Decipher concept graph", "files by concept adjacency, not folders", lines);
    }
    pub(in crate::app) fn ai_decipher_op22_list(&mut self) {
        let docs = self.decipher_docs();
        let from = self.active.min(docs.len().saturating_sub(1));
        let line = self.decipher_cursor_line();
        let report = crate::core::ai_decipher_ops_r42::change_impact_by_meaning(&docs, from, line, 0.5, 24);
        let mut lines = report.lines.clone();
        if let Some(target) = report.targets.first() {
            let landed = self.decipher_jump(target);
            lines.insert(0, format!("Executed: jumped to strongest coupled span {landed}"));
        }
        self.open_ai_lines("💥 Decipher change-impact", "semantically coupled spans before you save", lines);
    }
    pub(in crate::app) fn ai_decipher_op23_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let report = crate::core::ai_decipher_ops_r42::log_story_segmentation(&text);
        self.open_ai_lines("📖 Decipher segmentation", "any stream auto-chaptered at change-points", report.lines);
    }
    pub(in crate::app) fn ai_decipher_op24_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let report = crate::core::ai_decipher_ops_r42::redundancy_meter(&text);
        self.open_ai_lines("♻ Decipher redundancy meter", "how much is predictable from the rest", report.lines);
    }
    pub(in crate::app) fn ai_decipher_op25_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let (line, col) = self.editor().map(|e| e.cursor()).unwrap_or((0, 0));
        let report = crate::core::ai_decipher_ops_r42::structure_refactor_preview(&text, line, col, None);
        self.open_ai_lines("🛠 Decipher structure refactor", "preview only — rename prompt pending", report.lines);
    }
    pub(in crate::app) fn ai_decipher_op26_list(&mut self) {
        let docs = self.decipher_docs();
        let from = self.active.min(docs.len().saturating_sub(1));
        let (left_name, left) = docs.get(from).cloned().unwrap_or_default();
        let (right_name, right) = docs.iter().enumerate()
            .find(|(i, _)| *i != from)
            .map(|(_, d)| d.clone())
            .unwrap_or_default();
        let report = crate::core::ai_decipher_ops_r42::multi_document_alignment(
            &left_name, &left, &right_name, &right, 0.5);
        self.open_ai_lines("🧬 Decipher alignment", "sequence-by-sequence across documents", report.lines);
    }
}
