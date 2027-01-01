//! App methods: ai intent (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn ai_intent_graph_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let graph = crate::core::ai_frontier::IntentGraph {
            edges: changed
                .iter()
                .map(|p| ("working-tree".to_string(), p.clone()))
                .collect(),
        };
        let focus = changed.first().cloned().unwrap_or_default();
        self.open_ai_lines(
            "🕸 Symbol intent graph",
            "load-bearing code and blast radius before AI edits",
            graph.lines(&focus),
        );
    }

    pub(in crate::app) fn ai_heal_loop_planner_list(&mut self) {
        let (_, diagnostics) = self.ai_live_signals();
        let iters = if diagnostics > 0 {
            vec![crate::core::ai_orchestration::HealIteration {
                diagnosis: format!("{diagnostics} diagnostic(s) on active file"),
                files_touched: 1,
                green: false,
            }]
        } else {
            Vec::new()
        };
        self.open_ai_lines(
            "🩹 Self-healing build loop planner",
            "diagnose, minimal fix, sandbox verify, hard stops",
            crate::core::ai_orchestration::heal_loop_lines(&iters, 5),
        );
    }

    pub(in crate::app) fn ai_dead_code_triage_list(&mut self) {
        self.open_ai_lines(
            "🧹 Dead-code triage (AI paths)",
            "wire, delete, or keep-with-reason; warnings toward zero",
            crate::core::ai_orchestration::dead_code_triage(&[]),
        );
    }

    pub(in crate::app) fn ai_recipe_drift_list(&mut self) {
        let recipe = crate::core::ai_frontier::infer_toolchain(&self.root_file_names());
        let mut pinned = std::collections::BTreeMap::new();
        pinned.insert(recipe.language.clone(), recipe.build.clone());
        for pin in &recipe.pinned {
            pinned.insert(pin.clone(), "pinned".to_string());
        }
        self.open_ai_lines(
            "🧪 Hermetic recipe drift (RP-09)",
            "environment failure is never scored as product failure",
            crate::core::ai_synthesis::recipe_drift_lines(&pinned, &Default::default()),
        );
    }

    pub(in crate::app) fn ai_hot_path_prophecy_list(&mut self) {
        let changed = self.ai_changed_lines(12, 400);
        self.open_ai_lines(
            "🔮 Performance prophecy",
            "hot paths predicted from code shape; benchmarks decide",
            crate::core::ai_synthesis::performance_prophecy_lines(&changed),
        );
    }

    pub(in crate::app) fn ai_intent_archaeology_audit_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let signals: Vec<crate::core::ai_assurance::IntentSignal> = changed
            .iter()
            .map(|f| crate::core::ai_assurance::IntentSignal {
                symbol: f.clone(),
                file: f.clone(),
                commits: 0,
                test_refs: 0,
                callers: 0,
                age_days: 0,
                doc_mentions: 0,
            })
            .collect();
        self.open_ai_lines(
            "🏺 Intent archaeology audit",
            "deletion risk from evidence; history signals feed this next",
            crate::core::ai_assurance::intent_archaeology_lines(&signals),
        );
    }

    pub(in crate::app) fn ai_architecture_drift_list(&mut self) {
        self.open_ai_lines(
            "🏛 Architecture drift oracle",
            "edges the codebase implies vs edges it actually has",
            crate::core::ai_governance::architecture_drift_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_refactor_transaction_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let steps: Vec<crate::core::ai_governance::RefactorStep> = changed
            .iter()
            .map(|f| crate::core::ai_governance::RefactorStep {
                file: f.clone(),
                symbol: String::new(),
                action: "review".into(),
                callers: 0,
                tests: 0,
            })
            .collect();
        self.open_ai_lines(
            "🧬 Whole-program refactor transaction",
            "one verified transaction across files, configs and docs",
            crate::core::ai_governance::refactor_transaction_lines(&steps),
        );
    }

    pub(in crate::app) fn ai_docs_drift_list(&mut self) {
        self.open_ai_lines(
            "📖 Living documentation drift",
            "docs that fail when they drift from behavior",
            crate::core::ai_governance::docs_drift_lines(&[], 0),
        );
    }

    pub(in crate::app) fn ai_self_healing_governor_list(&mut self) {
        self.open_ai_lines(
            "🩹 Self-healing build loop governor",
            "sandbox-only, capped, oscillation stops the loop",
            crate::core::ai_stewardship::self_healing_governor_lines(&[], 5),
        );
    }

    pub(in crate::app) fn ai_dead_code_wiring_audit_list(&mut self) {
        self.open_ai_lines(
            "🪦 Dead-code wiring audit",
            "wire, delete, or keep-with-reason; warnings priced",
            crate::core::ai_stewardship::dead_code_wiring_lines(&[], 0),
        );
    }

    pub(in crate::app) fn ai_intent_archaeology_list(&mut self) {
        self.open_ai_lines(
            "🏺 Intent archaeology evidence pack",
            "why a line exists, proven before deletion",
            crate::core::ai_verdict::intent_archaeology_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_perf_prophecy_list(&mut self) {
        self.open_ai_lines(
            "🔮 Performance prophecy verification",
            "predictions scored against measured profiles",
            crate::core::ai_verdict::perf_prophecy_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_blame_archaeology_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let records: Vec<crate::core::ai_closure::BlameArchaeology> = changed
            .iter()
            .map(|file| crate::core::ai_closure::BlameArchaeology {
                file: file.clone(),
                lines_total: 0,
                lines_with_commit_evidence: 0,
                shallow_clone: false,
                shallow_gap_lines: 0,
                author_committer_confusions: 0,
                oldest_evidence_age_days: 0,
                max_evidence_age_days: 0,
                extraction_complete: false,
            })
            .collect();
        self.open_ai_lines(
            "🏺 Blame archaeology extraction",
            "intent evidence from blame/history, gaps named",
            crate::core::ai_closure::blame_archaeology_lines(&records),
        );
    }

    pub(in crate::app) fn ai_blame_coverage_list(&mut self) {
        self.open_ai_lines(
            "🗺 Blame Extraction Coverage and Cache Honesty",
            "partial blame labeled partial; stale cache never impersonates head",
            crate::core::ai_continuity::blame_coverage_lines(&[]),
        );
    }
}
