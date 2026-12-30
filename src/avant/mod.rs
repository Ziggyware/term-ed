//! The avant-garde suite: twenty improvements that deliberately sit
//! *outside* the safety/planning programme currently in flight
//! (DAG planning, checkpoints, verification gates, review/test
//! feedback, adaptive context compaction, query planning,
//! provenance, redaction, trust boundaries, scoped permissions,
//! audited/idempotent tools, dry-run patches, run cancellation,
//! model routing, adaptive sampling, persistent conversations and
//! evaluation).
//!
//! Each module is a pure, deterministic core with its own tests; the
//! host (agent loop, supervision ledger, editor UI) calls them from
//! the integration points documented in `docs/avant-garde.md`.
//! Features are individually disable-able via
//! [`crate::config::AvantConfig::disabled`] using their `AV-NN` id.

pub mod attention;
pub mod debt;
pub mod dreaming;
pub mod drift;
pub mod dwell;
pub mod energy;
pub mod immune;
pub mod intent;
pub mod learning;
pub mod pollination;
pub mod polyphony;
pub mod presence;
pub mod prognostics;
pub mod serendipity;
pub mod skeleton;
pub mod sliders;
pub mod sonify;
pub mod speculation;
pub mod time_travel;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AvantFeature {
    pub id: &'static str,
    pub name: &'static str,
    pub suite: &'static str,
    pub summary: &'static str,
    /// The in-flight item this feature is most easily confused with,
    /// and therefore the one its docs must distinguish from.
    pub nearest_in_flight: &'static str,
}

/// The twenty avant-garde improvements, in AV-01..AV-20 order.
pub const FEATURES: &[AvantFeature] = &[
    AvantFeature { id: "AV-01", name: "Counterfactual Futures Tournament", suite: "Speculation & Time", summary: "Mutually exclusive candidate futures compete in a Pareto tournament before any of them is executed.", nearest_in_flight: "DAG planning" },
    AvantFeature { id: "AV-02", name: "Causal Time-Travel Graph", suite: "Speculation & Time", summary: "Branching edit-history graph: undo navigates time instead of destroying it; branches reunite at their LCA.", nearest_in_flight: "checkpoints" },
    AvantFeature { id: "AV-03", name: "Intent Lattice Clarifier", suite: "Speculation & Time", summary: "Asks the one clarifying question with maximum information gain — or proceeds silently when the lattice is peaked.", nearest_in_flight: "query planning" },
    AvantFeature { id: "AV-04", name: "Failure Museum", suite: "Speculation & Time", summary: "Cross-run immune memory of past failures; new steps resembling old disasters raise decaying warnings.", nearest_in_flight: "evaluation" },
    AvantFeature { id: "AV-05", name: "Opportunistic Dreaming", suite: "Speculation & Time", summary: "Idle-time consolidation that mines recurring episodes into reusable skills and reports stale ones.", nearest_in_flight: "adaptive context compaction" },
    AvantFeature { id: "AV-06", name: "What-If Trade-off Sliders", suite: "Cognition & Attention", summary: "A five-axis preference vector (speed/correctness/brevity/autonomy/novelty) mapped onto concrete agent conduct.", nearest_in_flight: "model routing" },
    AvantFeature { id: "AV-07", name: "Interruption Thermostat", suite: "Cognition & Attention", summary: "Attention-aware notice batching: urgency vs current activity, with coalesced digests.", nearest_in_flight: "run cancellation" },
    AvantFeature { id: "AV-08", name: "Flow-State Guard", suite: "Cognition & Attention", summary: "Typing-rhythm classifier that protects deep flow from everything except true urgency.", nearest_in_flight: "adaptive sampling" },
    AvantFeature { id: "AV-09", name: "Apprenticeship Scaffolding Decay", suite: "Cognition & Attention", summary: "Per-concept mastery model fading explanation depth from walkthrough to silence as skill grows.", nearest_in_flight: "persistent conversations" },
    AvantFeature { id: "AV-10", name: "Serendipity Engine", suite: "Cognition & Attention", summary: "Budgeted, exposure-penalised useful tangents that break the retrieval filter bubble.", nearest_in_flight: "query planning" },
    AvantFeature { id: "AV-11", name: "Workspace Prognostics", suite: "Living Workspace", summary: "A digital twin forecasting hot files and breakage risk from churn, co-change and failing tests.", nearest_in_flight: "query planning" },
    AvantFeature { id: "AV-12", name: "Tech-Debt Interest Accrual", suite: "Living Workspace", summary: "Debt items compound daily; the portfolio ranks the most expensive unfixed wart first.", nearest_in_flight: "evaluation" },
    AvantFeature { id: "AV-13", name: "Semantic Skeleton Reader", suite: "Living Workspace", summary: "Importance-ordered folding for humans: entry points and focus survive any line budget.", nearest_in_flight: "adaptive context compaction" },
    AvantFeature { id: "AV-14", name: "Living Documentation Drift Sentinel", suite: "Living Workspace", summary: "Continuous radar for stale doc claims: missing symbols, changed signatures, unverified seasons.", nearest_in_flight: "verification gates" },
    AvantFeature { id: "AV-15", name: "Cross-Project Pollination", suite: "Living Workspace", summary: "Proven patterns from one repo proposed as transplants where another repo has a matching gap.", nearest_in_flight: "persistent conversations" },
    AvantFeature { id: "AV-16", name: "Energy-Aware Choreography", suite: "Body, People & Senses", summary: "Battery- and thermal-aware scheduling: deferrable work waits for a cooler, plugged-in moment.", nearest_in_flight: "model routing" },
    AvantFeature { id: "AV-17", name: "Sonification of Structure", suite: "Body, People & Senses", summary: "Nesting depth, brackets and diagnostics mapped to a pentatonic audio grammar for eyes-free navigation.", nearest_in_flight: "review/test feedback" },
    AvantFeature { id: "AV-18", name: "Polyphonic Lane Assignment", suite: "Body, People & Senses", summary: "Concurrent writers take musical lanes (melody/harmony/bass/percussion); collisions resolve by priority.", nearest_in_flight: "scoped permissions" },
    AvantFeature { id: "AV-19", name: "Presence Ghosts", suite: "Body, People & Senses", summary: "Expiring ambient presence records: who is where, on which line, doing what.", nearest_in_flight: "trust boundaries" },
    AvantFeature { id: "AV-20", name: "Dwell-to-Invoke Ambient Intent", suite: "Body, People & Senses", summary: "Cursor-rest timing infers micro-intents (explain/refactor/test/search) with no prompt box at all.", nearest_in_flight: "persistent conversations" },
];

/// Look up a feature descriptor by `AV-NN` id.
pub fn by_id(id: &str) -> Option<&'static AvantFeature> {
    FEATURES.iter().find(|feature| feature.id == id)
}

/// Features enabled under `config` (master switch on, id not disabled).
pub fn enabled_features(config: &crate::config::AvantConfig) -> Vec<&'static AvantFeature> {
    FEATURES
        .iter()
        .filter(|feature| config.allows(feature.id))
        .collect()
}

/// JSON snapshot of the suite for status surfaces (settings summary,
/// supervision ledger, AG-UI). Pure data; rendering is the host's job.
pub fn report(config: &crate::config::AvantConfig) -> serde_json::Value {
    let enabled = enabled_features(config);
    serde_json::json!({
        "suite": "avant-garde",
        "enabled": config.enabled,
        "enabled_count": enabled.len(),
        "total_count": FEATURES.len(),
        "features": enabled.iter().map(|f| serde_json::json!({
            "id": f.id,
            "name": f.name,
            "suite": f.suite,
            "summary": f.summary,
        })).collect::<Vec<_>>(),
        "disabled_ids": config.disabled.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AvantConfig;

    #[test]
    fn exactly_twenty_unique_features() {
        assert_eq!(FEATURES.len(), 20);
        let mut ids: Vec<&str> = FEATURES.iter().map(|f| f.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 20);
        for (index, feature) in FEATURES.iter().enumerate() {
            assert_eq!(feature.id, format!("AV-{:02}", index + 1));
        }
    }

    #[test]
    fn lookup_and_enablement_are_consistent() {
        assert_eq!(by_id("AV-07").unwrap().name, "Interruption Thermostat");
        assert!(by_id("AV-21").is_none());
        let mut config = AvantConfig::default();
        assert_eq!(enabled_features(&config).len(), 20);
        config.disabled = vec!["AV-03".into(), "AV-17".into()];
        assert_eq!(enabled_features(&config).len(), 18);
        config.enabled = false;
        assert!(enabled_features(&config).is_empty());
    }

    #[test]
    fn report_counts_match_configuration() {
        let mut config = AvantConfig::default();
        config.disabled = vec!["AV-01".into()];
        let report = report(&config);
        assert_eq!(report["total_count"], 20);
        assert_eq!(report["enabled_count"], 19);
        assert_eq!(report["features"][0]["id"], "AV-02");
    }
}
