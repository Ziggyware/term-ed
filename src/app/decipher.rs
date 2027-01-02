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
        self.open_ai_lines(
            "🔮 Universal structure decipher",
            "all data the same; structure discovered mathematically",
            crate::core::ai_decipher::analysis_lines(&text),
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
        self.open_ai_lines(
            "🐝 Swarm territories",
            "agent attention by meaning cluster",
            crate::core::ai_decipher::swarm_lines(&text, 4),
        );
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
            crate::core::ai_decipher_r41::toggle_duplicate_folds(
                &key, version, &text, &settings,
            );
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
        match crate::core::ai_decipher_r41::teleport_to_place_anchor(
            &root, &path, &text, &settings,
        ) {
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

    pub(in crate::app) fn ai_decipher_teleport_ops_list(&mut self) {
        let docs = self.decipher_docs();
        let from = self.active.min(docs.len().saturating_sub(1));
        let line = self.decipher_cursor_line();
        self.open_ai_lines(
            "🌀 Decipher semantic teleport",
            "next place about the same thing, any open file",
            crate::core::ai_decipher_ops_r41::semantic_teleport(&docs, from, line, 12).lines,
        );
    }

    pub(in crate::app) fn ai_decipher_fold_any_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "📁 Decipher structure folds",
            "folds discovered from the data itself, any file type",
            crate::core::ai_decipher_ops_r41::structure_folds(&text).lines,
        );
    }

    pub(in crate::app) fn ai_decipher_anomaly_pins_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "📌 Decipher anomaly pins",
            "windows far from everything around them",
            crate::core::ai_decipher_ops_r41::anomaly_pins(&text, 12).lines,
        );
    }

    pub(in crate::app) fn ai_decipher_duplicate_collapse_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "⧉ Decipher duplicate collapse",
            "read each idea once",
            crate::core::ai_decipher_ops_r41::duplicate_collapse(
                &text,
                &crate::core::ai_decipher_r40::DecipherSettings::default(),
            )
            .lines,
        );
    }

    pub(in crate::app) fn ai_decipher_reading_terrain_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🗺 Decipher reading terrain",
            "where the meaning is dense, sparse, or strange",
            crate::core::ai_decipher_ops_r41::reading_terrain(&text, 16).lines,
        );
    }

    pub(in crate::app) fn ai_decipher_boundary_selection_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let (start, end) = match self.editor() {
            Some(e) => (
                e.doc.pos(e.sel.start()).0,
                e.doc.pos(e.sel.end()).0,
            ),
            None => (0, 0),
        };
        self.open_ai_lines(
            "🎯 Decipher boundary selection",
            "selection snapped to discovered sequence boundaries",
            crate::core::ai_decipher_ops_r41::boundary_selection(&text, start, end).lines,
        );
    }

    pub(in crate::app) fn ai_decipher_intent_minimap_list(&mut self) {
        let (text, _, viewport) = self.decipher_buffer();
        let line = self.decipher_cursor_line();
        self.open_ai_lines(
            "🧭 Decipher intent minimap",
            "the file by meaning, viewport marked",
            crate::core::ai_decipher_ops_r41::intent_minimap(&text, viewport.max(24), line).lines,
        );
    }

    pub(in crate::app) fn ai_decipher_prefetch_list(&mut self) {
        let (text, _, viewport) = self.decipher_buffer();
        let line = self.decipher_cursor_line();
        self.open_ai_lines(
            "🔮 Decipher predictive prefetch",
            "ranges worth pre-rendering for where you are heading",
            crate::core::ai_decipher_ops_r41::predictive_prefetch(
                &text,
                line,
                240.0,
                viewport,
                &[line],
            )
            .lines,
        );
    }

    pub(in crate::app) fn ai_decipher_semantic_diff_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let saved = self.decipher_saved_text();
        self.open_ai_lines(
            "🧬 Decipher semantic diff",
            "what changed in meaning vs the saved file",
            crate::core::ai_decipher_ops_r41::semantic_diff(&saved, &text).lines,
        );
    }

    pub(in crate::app) fn ai_decipher_compression_summary_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🗜 Decipher compression summary",
            "the lines that carry most of the meaning",
            crate::core::ai_decipher_ops_r41::compression_summary(&text, 0.8, 12).lines,
        );
    }

    pub(in crate::app) fn ai_decipher_drift_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let saved = self.decipher_saved_text();
        self.open_ai_lines(
            "🌊 Decipher drift",
            "meaning drift vs the saved file",
            crate::core::ai_decipher_ops_r41::drift_report(&saved, &text, 0.25).lines,
        );
    }

    pub(in crate::app) fn ai_decipher_sequence_undo_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "↩ Decipher sequence undo units",
            "undo by discovered sequence, not by keystroke",
            crate::core::ai_decipher_ops_r41::sequence_undo_units(&text, &[]).lines,
        );
    }

    pub(in crate::app) fn ai_decipher_meaning_bookmarks_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let root = self.explorer.root.clone();
        let path = self
            .editor()
            .and_then(|e| e.doc.path.clone())
            .map(|p| crate::search::relative(&root, &p))
            .unwrap_or_else(|| "untitled".to_string());
        self.open_ai_lines(
            "🔖 Decipher meaning bookmarks",
            "bookmarks that relocate by meaning after edits",
            crate::core::ai_decipher_ops_r41::meaning_bookmark_lines(&root, &path, &text),
        );
    }

    pub(in crate::app) fn ai_decipher_structural_search_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let query = crate::core::ai_decipher_ops_r41::parse_structural_query(
            "long repeated anomalous sequences",
        );
        self.open_ai_lines(
            "🔎 Decipher structural search",
            "long, repeated, anomalous sequences",
            crate::core::ai_decipher_ops_r41::structural_search(&text, &query).lines,
        );
    }

    pub(in crate::app) fn ai_decipher_cross_file_list(&mut self) {
        let docs = self.decipher_docs();
        let root = self.explorer.root.clone();
        let settings = crate::core::ai_decipher_r41::settings(&root);
        // BGE feed only when the setting asks for model embeddings:
        // it can block on the local server, hashed fallback is instant.
        let feed = settings.prefer_model_embeddings.then(|| {
            crate::core::ai_decipher_r41::BgeEmbeddingFeed::new(
                crate::provider::local_endpoint(&self.preferences.agent),
                crate::local_server::embedding_model_for(
                    &self.preferences.agent.embedding_model,
                ),
            )
        });
        let lines = crate::core::ai_decipher_r41::cross_file_lines(
            &docs,
            &settings,
            feed.as_ref().map(|f| f as &dyn crate::core::ai_decipher_r40::EmbeddingFeed),
        );
        self.open_ai_lines(
            "🔗 Decipher cross-file matches",
            "same sequence, different files",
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
        match crate::core::ai_decipher_r41::save_place_anchor(
            &root, &path, &text, line, &settings,
        ) {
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
        let Some(mut ghost) =
            crate::core::ai_decipher_views_r41::predict_ghost(&text, line, 12)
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

    pub(in crate::app) fn ai_demonstration_apply_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let line = self.decipher_cursor_line();
        // Demonstrate on the word under the caret: preview where the
        // same token change would propagate. Nothing is applied.
        let word = self
            .symbol_under_caret()
            .map(|w| w.text)
            .unwrap_or_default();
        let edits = if word.is_empty() {
            Vec::new()
        } else {
            crate::core::ai_decipher_views_r41::plan_demonstration(
                &text,
                line,
                &word,
                &word,
            )
        };
        self.open_ai_lines(
            "🎓 Refactor by demonstration",
            "preview only — nothing applied",
            crate::core::ai_decipher_views_r41::span_edit_preview_lines(
                "Demonstration",
                &edits,
            ),
        );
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
            crate::core::ai_decipher_views_r41::repair_references(&saved, &text, &name)
                .lines()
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
}
