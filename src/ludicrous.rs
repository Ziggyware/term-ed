//! Ludicrous AI features L-01..L-20 (docs/ludicrous-ai.md).
//!
//! Twenty command-driven capabilities built on the avant/ai cores.
//! Each feature is a bounded, deterministic core (packet modules
//! `ludicrous_plan`, `ludicrous_repo`, `ludicrous_memory`,
//! `ludicrous_ops`) that runs end-to-end from a palette command to a
//! visible report, degrades gracefully with the small local model
//! (no model call is required for the core loop), never blocks on
//! unbounded work, and never mutates user files silently: writes go
//! to `.termed/ludicrous/` artifacts or are preview-only.

use std::io::Write;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LudicrousFeature {
    pub id: &'static str,
    pub name: &'static str,
    /// Prompt shown when the command needs user input; empty = run now.
    pub prompt: &'static str,
    pub summary: &'static str,
}

pub const FEATURES: &[LudicrousFeature] = &[
    LudicrousFeature {
        id: "L-01",
        name: "Intent Compiler",
        prompt: "Goal to compile into a plan DAG",
        summary: "Natural-language goal -> executable multi-step plan DAG with dependencies, checkpoints and rollback points; written for approval before any run.",
    },
    LudicrousFeature {
        id: "L-02",
        name: "Counterfactual Branching",
        prompt: "Approaches separated by ';' (blank = diff existing timelines)",
        summary: "Fork workspace snapshots into parallel timelines, diff outcomes, merge the winner manually.",
    },
    LudicrousFeature {
        id: "L-03",
        name: "Proof-Carrying Edits",
        prompt: "",
        summary: "Every diff ships machine-checked evidence; unverified edits are flagged per file.",
    },
    LudicrousFeature {
        id: "L-04",
        name: "Semantic Time Machine",
        prompt: "What are you looking for in history? e.g. when did auth get slow",
        summary: "Query codebase history by meaning over git log; ranked commits to jump to.",
    },
    LudicrousFeature {
        id: "L-05",
        name: "Living Specification",
        prompt: "",
        summary: "Infer spec/invariants from code+tests and report drift against the inferred contract.",
    },
    LudicrousFeature {
        id: "L-06",
        name: "Adversarial Twin",
        prompt: "",
        summary: "Second agent attacks the active file/diff: panic paths, edge cases, injection, unbounded allocation.",
    },
    LudicrousFeature {
        id: "L-07",
        name: "Cost/Latency Oracle",
        prompt: "Task to price (add $budget, e.g. refactor auth $2)",
        summary: "Predicted tokens/time/cost local vs custom, routing recommendation under your budget cap.",
    },
    LudicrousFeature {
        id: "L-08",
        name: "Memory Palace",
        prompt: "remember: X | forget: X | query | blank = list",
        summary: "Persistent cross-session project memory with provenance and decay, user-editable.",
    },
    LudicrousFeature {
        id: "L-09",
        name: "Skill Forge",
        prompt: "Workflow to forge into a skill (blank = mine history)",
        summary: "Repeated workflows become a proposed reusable skill, pending your approval.",
    },
    LudicrousFeature {
        id: "L-10",
        name: "Whole-Repo Refactor Engine",
        prompt: "old_name -> new_name",
        summary: "Rename across the repo with preview of every site; atomic apply stays approval-gated.",
    },
    LudicrousFeature {
        id: "L-11",
        name: "Bug Oracle",
        prompt: "",
        summary: "Churn x complexity x past-fix mining ranks likely defect locations.",
    },
    LudicrousFeature {
        id: "L-12",
        name: "Test Synthesizer",
        prompt: "",
        summary: "Property/fuzz tests generated from signatures, scored by mutation-kill heuristics.",
    },
    LudicrousFeature {
        id: "L-13",
        name: "Dependency Surgeon",
        prompt: "",
        summary: "Outdated/vulnerable/bloated dependency analysis with upgrade order.",
    },
    LudicrousFeature {
        id: "L-14",
        name: "Performance Prophet",
        prompt: "Optional path filter",
        summary: "Hot-path anti-pattern scan with estimated gain class and concrete fixes.",
    },
    LudicrousFeature {
        id: "L-15",
        name: "Natural-Language Debugger",
        prompt: "Describe the symptom",
        summary: "Hypotheses, suspect files, bisect plan and probe suggestions with evidence trail.",
    },
    LudicrousFeature {
        id: "L-16",
        name: "Architecture Cartographer",
        prompt: "Module/file for blast radius (blank = whole graph)",
        summary: "Live module graph, cycles, layering violations, what-breaks-if-I-change-X.",
    },
    LudicrousFeature {
        id: "L-17",
        name: "Pair-Programmer Telepathy",
        prompt: "Prefix to complete (blank = active file tail)",
        summary: "Ghost completion candidates from workspace corpus, accept word/line/block splits.",
    },
    LudicrousFeature {
        id: "L-18",
        name: "Meeting-to-Code",
        prompt: "Paste transcript/issue text (blank = active file)",
        summary: "Decisions, action items and acceptance criteria extracted into tasks + plan.",
    },
    LudicrousFeature {
        id: "L-19",
        name: "Self-Healing Build",
        prompt: "",
        summary: "Run the build check bounded, diagnose errors, propose minimal fixes, verify command.",
    },
    LudicrousFeature {
        id: "L-20",
        name: "Sovereignty Dashboard",
        prompt: "blank = report | wipe = delete ludicrous memory/index/cache",
        summary: "Every AI action logged with destination; one command revokes/wipes local AI state.",
    },
];

pub fn by_id(id: &str) -> Option<&'static LudicrousFeature> {
    FEATURES.iter().find(|f| f.id == id)
}

/// Run one feature core and return report rows (title, hint).
/// Appends to the sovereignty log when `log` is set.
pub fn run(
    id: &str,
    root: &Path,
    input: &str,
    active: Option<(&Path, &str)>,
    log: bool,
) -> Vec<(String, String)> {
    if log {
        log_invocation(root, id);
    }
    let rows = match id {
        "L-01" => crate::ludicrous_plan::intent_compiler(root, input, active),
        "L-02" => crate::ludicrous_plan::counterfactual_branching(root, input, active),
        "L-03" => crate::ludicrous_plan::proof_carrying_edits(root, input, active),
        "L-04" => crate::ludicrous_repo::semantic_time_machine(root, input, active),
        "L-05" => crate::ludicrous_repo::living_specification(root, input, active),
        "L-06" => crate::ludicrous_plan::adversarial_twin(root, input, active),
        "L-07" => crate::ludicrous_memory::cost_latency_oracle(root, input, active),
        "L-08" => crate::ludicrous_memory::memory_palace(root, input, active),
        "L-09" => crate::ludicrous_memory::skill_forge(root, input, active),
        "L-10" => crate::ludicrous_repo::whole_repo_refactor(root, input, active),
        "L-11" => crate::ludicrous_repo::bug_oracle(root, input, active),
        "L-12" => crate::ludicrous_ops::test_synthesizer(root, input, active),
        "L-13" => crate::ludicrous_ops::dependency_surgeon(root, input, active),
        "L-14" => crate::ludicrous_ops::performance_prophet(root, input, active),
        "L-15" => crate::ludicrous_ops::natural_language_debugger(root, input, active),
        "L-16" => crate::ludicrous_repo::architecture_cartographer(root, input, active),
        "L-17" => crate::ludicrous_memory::ghost_telepathy(root, input, active),
        "L-18" => crate::ludicrous_ops::meeting_to_code(root, input, active),
        "L-19" => crate::ludicrous_plan::self_healing_build(root, input, active),
        "L-20" => crate::ludicrous_memory::sovereignty_dashboard(root, input, active),
        _ => vec![(
            format!("Unknown ludicrous feature {id}"),
            "Expected L-01..L-20; see docs/ludicrous-ai.md".into(),
        )],
    };
    if rows.is_empty() {
        vec![(
            "No results".into(),
            "The feature ran but found nothing to report".into(),
        )]
    } else {
        rows
    }
}

fn log_invocation(root: &Path, id: &str) {
    let dir = root.join(".termed/ludicrous");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("sovereignty.log"))
    {
        let _ = writeln!(file, "{secs}\t{id}\tlocal-core\tno-data-sent");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn twenty_features_unique_ids() {
        assert_eq!(FEATURES.len(), 20);
        for (i, f) in FEATURES.iter().enumerate() {
            assert_eq!(f.id, format!("L-{:02}", i + 1));
            assert!(by_id(f.id).is_some());
        }
        assert!(by_id("L-21").is_none());
    }
}
