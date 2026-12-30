//! Integration tests for AV-61..AV-80 (docs/avant-garde-symbiotic.md).

use std::collections::BTreeSet;

use termed::avant::anomaly::{Direction, MetricPoint, detect};
use termed::avant::api_surface::{
    DeclKind, Declaration, diff as api_diff, extract as extract_surface,
};
use termed::avant::archaeology::{HistoryEvent, HistoryKind, excavate};
use termed::avant::build_replay::{BuildNode, plan as build_plan};
use termed::avant::capacity::{WorkTask, plan as plan_capacity};
use termed::avant::chorded_text::{ChordDecoder, ChordLayout, decode_presses};
use termed::avant::commit_splitter::{Hunk, HunkKind, split, validate};
use termed::avant::event_rules::{Event, Rule, evaluate};
use termed::avant::example_miner::{find_sites, generalize, transfer};
use termed::avant::glossary::mine;
use termed::avant::log_timeline::{compress, peak_minute};
use termed::avant::narration::{ChangeEvent, ChangeKind, NarrationLevel, narrate, total_seconds};
use termed::avant::pattern_forge::{forge, matches};
use termed::avant::refactor_portfolio::{RefactorItem, optimize};
use termed::avant::review_triage::{ChangedFile, RiskBand, triage};
use termed::avant::search_rescue::rescue;
use termed::avant::selection_algebra::{
    CharRange, complement, covered_len, intersect, subtract, union,
};
use termed::avant::tour::{TourNode, tour};
use termed::avant::transcript_tasks::{ExtractKind, actionable, extract};
use termed::avant::version_matrix::{Component, VersionOption, solve};
use termed::avant::{FEATURES, by_id, enabled_features};
use termed::config::Preferences;

#[test]
fn registry_now_spans_eighty_three_features() {
    assert_eq!(FEATURES.len(), 83);
    assert_eq!(by_id("AV-61").unwrap().name, "API Surface Cartographer");
    assert_eq!(by_id("AV-70").unwrap().name, "Refactor Portfolio Optimizer");
    assert_eq!(
        by_id("AV-80").unwrap().name,
        "Transcript-to-Tasks Extractor"
    );
    assert_eq!(by_id("AV-81").unwrap().name, "Agent Face Theatre");
    assert_eq!(by_id("AV-82").unwrap().name, "Paper Post Couriers");
    assert_eq!(by_id("AV-83").unwrap().name, "Ultra Luxe Demoscene");
    assert!(by_id("AV-84").is_none());
    let mut prefs = Preferences::default();
    prefs.avant.disabled = vec!["AV-77".into()];
    assert_eq!(enabled_features(&prefs.avant).len(), 82);
    prefs.validate().unwrap();
    prefs.avant.disabled = vec!["AV-84".into()];
    assert!(prefs.validate().is_err());
}

#[test]
fn api_surface_extracts_and_diffs_public_declarations() {
    let before =
        extract_surface("pub fn render() -> bool { true }\npub struct Widget { pub id: u64 }");
    let names: Vec<&str> = before.iter().map(|d| d.name.as_str()).collect();
    assert!(names.contains(&"render"));
    assert!(names.contains(&"Widget"));
    assert!(before.iter().any(|d| d.kind == DeclKind::Function));

    let after = extract_surface(
        "pub fn render(w: u32) -> bool { w > 0 }\npub struct Widget { pub id: u64 }\npub fn draw() {}",
    );
    let diff = api_diff(&before, &after);
    assert!(diff.changed.iter().any(|c| c.name == "render"));
    assert!(diff.added.iter().any(|d| d.name == "draw"));
    assert!(diff.breaking);

    // A hand-built declaration with no counterpart is a removal.
    let gone = vec![Declaration {
        kind: DeclKind::Function,
        name: "render".to_string(),
        signature: "fn render()".to_string(),
    }];
    let removal = api_diff(&gone, &[]);
    assert_eq!(removal.removed.len(), 1);
    assert!(removal.breaking);
}

#[test]
fn build_replay_orders_dependencies_first_and_reports_cycles() {
    let nodes = vec![
        BuildNode::new(
            "app",
            vec!["src/main.rs".to_string()],
            vec!["lib".to_string()],
        ),
        BuildNode::new(
            "lib",
            vec!["src/lib.rs".to_string()],
            vec!["core".to_string()],
        ),
        BuildNode::new("core", vec!["src/core.rs".to_string()], vec![]),
        BuildNode::new("docs", vec!["README.md".to_string()], vec![]),
    ];
    let changed: BTreeSet<String> = ["src/core.rs".to_string()].into_iter().collect();
    let plan = build_plan(&nodes, &changed);
    assert!(plan.errors.is_empty(), "{:?}", plan.errors);
    assert_eq!(plan.order.first().map(String::as_str), Some("core"));
    assert!(
        plan.order.iter().position(|n| n == "lib").unwrap()
            < plan.order.iter().position(|n| n == "app").unwrap()
    );
    assert!(!plan.affected.contains(&"docs".to_string()));

    let cyclic = vec![
        BuildNode::new("a", vec!["a.in".to_string()], vec!["b".to_string()]),
        BuildNode::new("b", vec!["b.in".to_string()], vec!["a".to_string()]),
    ];
    let changed_a: BTreeSet<String> = ["a.in".to_string()].into_iter().collect();
    let broken = build_plan(&cyclic, &changed_a);
    assert!(
        broken.errors.iter().any(|e| e.contains("cycle")),
        "{:?}",
        broken.errors
    );
}

#[test]
fn review_triage_ranks_security_sensitive_churn_first() {
    let mut auth = ChangedFile::new("src/auth.rs", 400, 350);
    auth.security_sensitive = true;
    auth.complexity_delta = 25;
    let mut readme = ChangedFile::new("README.md", 12, 3);
    readme.touches_tests = false;
    readme.complexity_delta = 0;
    let entries = triage(&[readme, auth]);
    assert_eq!(entries[0].path, "src/auth.rs");
    assert!(entries[0].score >= entries[1].score);
    assert_eq!(entries[0].band, RiskBand::Critical);
    assert!(!entries[0].reasons.is_empty());
}

#[test]
fn narration_scales_with_level_and_estimates_speaking_time() {
    let events = vec![
        ChangeEvent::new(ChangeKind::Created, "src/new.rs")
            .with_symbols(vec!["parse".to_string()], vec![])
            .with_lines(120),
        ChangeEvent::new(ChangeKind::Modified, "src/old.rs").with_lines(30),
        ChangeEvent::new(ChangeKind::Deleted, "src/dead.rs"),
    ];
    let headline = narrate(&events, NarrationLevel::Headline);
    let detail = narrate(&events, NarrationLevel::Detail);
    assert!(!headline.is_empty());
    assert!(headline.len() <= detail.len());
    assert!(detail.iter().all(|s| s.seconds >= 1));
    assert_eq!(
        total_seconds(&detail),
        detail.iter().map(|s| s.seconds).sum::<u64>()
    );
    assert!(detail.iter().any(|s| s.text.contains("new.rs")));
}

#[test]
fn archaeology_reconstructs_symbol_biography() {
    let events = vec![
        HistoryEvent::new(3, "render", HistoryKind::Introduced, "feat: add render"),
        HistoryEvent::new(10, "render", HistoryKind::Modified, "fix: edge case"),
        HistoryEvent::new(10, "render", HistoryKind::Modified, "fix: another edge"),
        HistoryEvent::new(12, "parse", HistoryKind::Introduced, "feat: parser"),
        HistoryEvent::new(40, "render", HistoryKind::Removed, "refactor: drop render"),
    ];
    let dig = excavate("render", &events);
    assert_eq!(dig.first_day, Some(3));
    assert_eq!(dig.last_day, Some(40));
    assert_eq!(dig.active_days, 3);
    assert_eq!(dig.introductions, 1);
    assert_eq!(dig.removals, 1);
    let total: usize = dig.intent_counts.values().sum();
    assert_eq!(total, 4);
}

#[test]
fn example_miner_transfers_an_edit_to_analogous_sites() {
    // Only the changed token is captured; shared context stays literal.
    let template = generalize("log ( level )", "trace ( level )");
    let sites = find_sites(
        &template,
        &["log ( level )", "print ( level )", "log ( error )"],
    );
    assert_eq!(sites.len(), 2);
    assert_eq!(sites[0].capture, vec!["log".to_string()]);
    assert_eq!(sites[0].after, "trace ( level )");
    assert_eq!(
        transfer(&template, "warn ( level )").as_deref(),
        Some("trace ( level )")
    );
    assert!(transfer(&template, "log ( error )").is_none());
}

#[test]
fn anomaly_sentinel_flags_spikes_not_calm_days() {
    let values = [10.0, 11.0, 9.0, 10.0, 12.0, 10.0, 11.0, 9.0, 10.0, 100.0];
    let points: Vec<MetricPoint> = values
        .iter()
        .enumerate()
        .map(|(i, v)| MetricPoint::new(i as u64, "builds", *v))
        .collect();
    let found = detect(&points, 3.5);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].day, 9);
    assert_eq!(found[0].direction, Direction::Spike);
    assert!(detect(&points[..5], 3.5).is_empty());
}

#[test]
fn capacity_packs_whole_tasks_and_reports_lateness() {
    let tasks = vec![
        WorkTask::new("first", 30, 0, 1),
        WorkTask::new("second", 60, 0, 2),
        WorkTask::new("huge", 500, 5, 3),
    ];
    let plan = plan_capacity(&tasks, &[30, 120]);
    let by_id = |id: &str| plan.scheduled.iter().find(|t| t.id == id);
    assert_eq!(by_id("first").map(|t| t.day), Some(0));
    assert_eq!(by_id("second").map(|t| t.day), Some(1));
    assert!(plan.late.contains(&"second".to_string()));
    assert!(plan.unscheduled.contains(&"huge".to_string()));
}

#[test]
fn commit_splitter_partitions_hunks_without_loss() {
    let hunks = vec![
        Hunk::new("h1", "src/auth.rs", HunkKind::Implementation, "auth"),
        Hunk::new("h2", "tests/auth_test.rs", HunkKind::Test, "auth"),
        Hunk::new("h3", "config/app.toml", HunkKind::Config, "config"),
        Hunk::new("h4", "docs/guide.md", HunkKind::Docs, "docs"),
    ];
    assert!(validate(&hunks).is_empty(), "{:?}", validate(&hunks));
    let commits = split(&hunks);
    let mut seen: Vec<String> = commits.iter().flat_map(|c| c.hunks.clone()).collect();
    seen.sort();
    assert_eq!(seen, vec!["h1", "h2", "h3", "h4"]);
    assert!(commits.iter().all(|c| !c.title.is_empty()));
    // The test hunk rides with its implementation concern.
    assert!(
        commits
            .iter()
            .any(|c| c.hunks.contains(&"h1".to_string()) && c.hunks.contains(&"h2".to_string()))
    );
}

#[test]
fn refactor_portfolio_picks_exact_best_subset() {
    let items = vec![
        RefactorItem::new("a", 10, 5, 1),
        RefactorItem::new("b", 9, 5, 1),
        RefactorItem::new("c", 4, 1, 9),
    ];
    let portfolio = optimize(&items, 5, 10);
    assert_eq!(portfolio.selected, vec!["a".to_string()]);
    assert_eq!(portfolio.total_value, 10);

    let roomy = optimize(&items, 11, 11);
    assert_eq!(roomy.total_value, 23);
    assert!(roomy.total_cost <= 11 && roomy.total_risk <= 11);
}

#[test]
fn glossary_folds_identifier_variants() {
    let texts = [
        "const session_token: &str = \"x\";",
        "let sessionToken = load_session_token();",
        "SESSION_TOKEN rotates hourly. The session tokens are opaque.",
    ];
    let entries = mine(&texts, 3);
    // Identifiers fold to word parts: session_token / sessionToken /
    // SESSION_TOKEN / tokens all feed the canonical term "token".
    let token = entries
        .iter()
        .find(|e| e.term == "token")
        .expect("token entry");
    assert!(token.count >= 4);
    assert!(token.forms.contains_key("token"));
    assert!(entries.iter().any(|e| e.term == "session"));
}

#[test]
fn search_rescue_repairs_failed_queries() {
    let split = rescue("getUserProfileData");
    assert!(!split.is_empty());
    assert!(split.iter().any(|s| s.query.contains(' ')));

    let stopped = rescue("the quick fox");
    assert!(stopped.iter().any(|s| s.query == "quick fox"));

    let singular = rescue("users");
    assert!(singular.iter().any(|s| s.query == "user"));
}

#[test]
fn tour_walks_breadth_first_and_reports_gaps() {
    let nodes = vec![
        TourNode::new(
            "main",
            "entry",
            "Program entry",
            vec!["router".to_string(), "ghost".to_string()],
        ),
        TourNode::new("router", "module", "Routing", vec!["store".to_string()]),
        TourNode::new("store", "module", "State", vec![]),
        TourNode::new("orphan", "module", "Unreached", vec![]),
    ];
    let tour = tour(&nodes, &["main"]);
    let ids: Vec<&str> = tour.stops.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, vec!["main", "router", "store"]);
    assert!(tour.missing.contains(&"ghost".to_string()));
    assert!(tour.unreached.contains(&"orphan".to_string()));
}

#[test]
fn event_rules_respect_cooldowns() {
    let rules = vec![Rule::new("fmt", "file-saved", "src/", "format", 10)];
    let events = vec![
        Event::new("file-saved", "src/a.rs", 100),
        Event::new("file-saved", "src/a.rs", 105),
        Event::new("file-saved", "src/a.rs", 111),
        Event::new("file-saved", "docs/b.md", 112),
    ];
    let decisions = evaluate(&rules, &events);
    assert!(decisions[0].applied);
    assert!(!decisions[1].applied);
    assert!(decisions[2].applied);
    assert_eq!(decisions.len(), 3);
}

#[test]
fn selection_algebra_composes_ranges() {
    let a = vec![CharRange::new(0, 10), CharRange::new(20, 30)];
    let b = vec![CharRange::new(5, 25)];
    assert_eq!(union(&a, &b), vec![CharRange::new(0, 30)]);
    assert_eq!(
        intersect(&a, &b),
        vec![CharRange::new(5, 10), CharRange::new(20, 25)]
    );
    assert_eq!(
        subtract(&a, &b),
        vec![CharRange::new(0, 5), CharRange::new(25, 30)]
    );
    assert_eq!(
        complement(&a, 32),
        vec![CharRange::new(10, 20), CharRange::new(30, 32)]
    );
    assert_eq!(covered_len(&a), 20);
}

#[test]
fn pattern_forge_induces_matcher_from_examples() {
    let template = forge(&["file-01.txt", "file-02.txt", "file-99.txt"]).expect("forgeable");
    assert!(matches(&template, "file-42.txt"));
    assert!(matches(&template, "file-01.txt"));
    assert!(!matches(&template, "file-ab.txt"));
    assert!(!matches(&template, "other-42.txt"));
    assert!(!describe_lacks(&template));
}

fn describe_lacks(template: &termed::avant::pattern_forge::PatternTemplate) -> bool {
    termed::avant::pattern_forge::describe(template).is_empty()
}

#[test]
fn log_timeline_compresses_bursts_and_finds_peak() {
    let lines = [
        "2026-01-01T10:15:03 ERROR timeout after 42ms",
        "2026-01-01T10:15:40 ERROR timeout after 99ms",
        "2026-01-01T10:15:59 ERROR timeout after 7ms",
        "2026-01-01T10:16:02 ERROR timeout after 12ms",
        "2026-01-01T10:16:30 WARN cache miss for key 1234",
    ];
    let bursts = compress(&lines);
    assert!(!bursts.is_empty());
    let biggest = bursts.iter().max_by_key(|b| b.count).unwrap();
    assert_eq!(biggest.count, 3);
    assert!(biggest.template.contains("timeout"));
    assert!(!biggest.template.contains("42"));
    assert_eq!(peak_minute(&lines), Some(biggest.minute));
}

#[test]
fn version_matrix_backtracks_to_compatible_assignment() {
    let components = vec![
        Component::new(
            "a",
            vec![
                VersionOption::new("v2", 20, &["new"], &["legacy"]),
                VersionOption::new("v1", 10, &["old"], &[]),
            ],
        ),
        Component::new(
            "b",
            vec![
                VersionOption::new("v2", 30, &["new"], &[]),
                VersionOption::new("v1", 5, &["legacy"], &[]),
            ],
        ),
    ];
    let required: BTreeSet<String> = ["new".to_string(), "legacy".to_string()]
        .into_iter()
        .collect();
    let solution = solve(&components, &required).expect("a compatible assignment exists");
    assert_eq!(solution.assignment["a"], "v2");
    assert_eq!(solution.assignment["b"], "v1");

    let impossible: BTreeSet<String> = ["teleport".to_string()].into_iter().collect();
    assert!(solve(&components, &impossible).is_none());
}

#[test]
fn chorded_text_decodes_presses_and_live_streams() {
    let layout = ChordLayout::new(vec![
        (vec!["s", "t"], "st"),
        (vec!["a"], "a"),
        (vec!["e"], "e"),
    ]);
    let presses = vec![vec!["s", "t"], vec!["a"], vec!["x", "y"]];
    let (text, unmapped) = decode_presses(&layout, &presses);
    assert_eq!(text, "sta");
    assert_eq!(unmapped.len(), 1);

    // Live decoder: nothing emits until every key is lifted.
    let mut decoder = ChordDecoder::new(layout.clone());
    decoder.press("s", true);
    decoder.press("t", true);
    assert_eq!(decoder.output, "");
    decoder.press("s", false);
    assert_eq!(decoder.output, "");
    decoder.press("t", false);
    assert_eq!(decoder.output, "st");
}

#[test]
fn transcript_extractor_harvests_tasks_owners_and_dues() {
    let transcript = "\
Ada: I will fix the flaky test by Friday.
Ben: Ship it when the gate passes?
Ada: We decided to freeze the schema.
Ben: TODO: update the docs, owner: Ben, due Friday";
    let items = extract(transcript);
    assert!(items.iter().any(|i| i.kind == ExtractKind::Task));
    assert!(items.iter().any(|i| i.kind == ExtractKind::Question));
    assert!(items.iter().any(|i| i.kind == ExtractKind::Decision));
    let task = items.iter().find(|i| i.speaker == "Ada").expect("Ada line");
    assert!(task.owner.is_some() || task.text.contains("fix"));

    let open = actionable(transcript);
    assert!(
        open.iter()
            .all(|i| i.kind == ExtractKind::Task || i.kind == ExtractKind::Question)
    );
    assert!(!open.is_empty());
}
