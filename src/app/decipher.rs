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
        let (text, line, viewport) = self.decipher_buffer();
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
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "📁 Fold all repeats",
            "read each idea once",
            crate::core::ai_decipher::fold_repeats_lines(&text),
        );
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
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🌀 Semantic teleport",
            "next relevant place",
            crate::core::ai_decipher::teleport_lines(&text, line),
        );
    }

    pub(in crate::app) fn ai_change_preview_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🔮 Change preview",
            "coupled spans that may break",
            crate::core::ai_decipher::change_preview_lines(&text, line),
        );
    }
}
