//! End-to-end smoke tests for the avant-garde suite (AV-01..AV-20)
//! through its public API, including the persisted config surface.

use termed::avant::attention::{Activity, FlowState, Notice, Thermostat, Urgency, classify_flow};
use termed::avant::debt::{DebtItem, report as debt_report};
use termed::avant::dreaming::{Episode, dream};
use termed::avant::drift::{Claim, check as drift_check};
use termed::avant::dwell::{DwellSample, MicroIntent, infer as dwell_infer, menu as dwell_menu};
use termed::avant::energy::{Job, Power, Thermal, choreograph};
use termed::avant::immune::Museum;
use termed::avant::intent::{Interpretation, Question, best_question, should_clarify};
use termed::avant::learning::{Apprentice, Depth};
use termed::avant::pollination::{Gap, PatternCard, propose};
use termed::avant::polyphony::{Lane, Voice, collisions};
use termed::avant::presence::{Ghost, Presence};
use termed::avant::prognostics::{CoChange, FileEvent, forecast};
use termed::avant::serendipity::{Curiosity, Serendipity};
use termed::avant::skeleton::{Symbol, skeleton};
use termed::avant::sliders::PreferenceVector;
use termed::avant::sonify::{cue_for_depth, sonify};
use termed::avant::speculation::{Future, tournament};
use termed::avant::time_travel::HistoryGraph;
use termed::avant::{FEATURES, by_id, enabled_features, report};
use termed::config::{AvantConfig, Preferences};

#[test]
fn registry_lists_eighty_three_features_with_stable_ids() {
    assert_eq!(FEATURES.len(), 83);
    assert_eq!(
        by_id("AV-01").unwrap().name,
        "Counterfactual Futures Tournament"
    );
    assert_eq!(
        by_id("AV-20").unwrap().name,
        "Dwell-to-Invoke Ambient Intent"
    );
    assert!(by_id("AV-00").is_none());
}

#[test]
fn config_gates_features_and_validates_bounds() {
    let mut prefs = Preferences::default();
    assert_eq!(enabled_features(&prefs.avant).len(), 83);
    prefs.avant.disabled = vec!["AV-17".into()];
    assert_eq!(enabled_features(&prefs.avant).len(), 82);
    prefs.validate().unwrap();

    prefs.avant.disabled = vec!["AV-99".into()];
    assert!(prefs.validate().is_err());

    let bad = AvantConfig {
        speculation_branches: 0,
        ..AvantConfig::default()
    };
    let mut prefs = Preferences {
        avant: bad,
        ..Preferences::default()
    };
    assert!(prefs.validate().is_err());

    prefs.avant = AvantConfig {
        enabled: false,
        ..AvantConfig::default()
    };
    assert!(enabled_features(&prefs.avant).is_empty());
    assert_eq!(report(&prefs.avant)["enabled_count"], 0);
}

#[test]
fn tournament_picks_a_champion_from_the_frontier() {
    let futures = vec![
        Future::new("safe", 0.05, 0.2, 0.5, 0.0),
        Future::new("ambitious", 0.4, 0.8, 1.0, 0.7),
        Future::new("dominated", 0.9, 0.9, 0.1, 0.0),
    ];
    let result = tournament(&futures);
    assert_eq!(result.eliminated, vec!["dominated".to_string()]);
    let champion = result.champion.unwrap();
    assert!(result.frontier.iter().any(|f| f.id == champion.id));
}

#[test]
fn history_graph_reunites_branches_at_their_merge_base() {
    let mut graph = HistoryGraph::new();
    assert!(graph.add(1, &[], "start"));
    assert!(graph.add(2, &[1], "agent edits parser"));
    assert!(graph.add(3, &[1], "human edits tests"));
    assert!(graph.add(4, &[2, 3], "reconciled"));
    assert_eq!(graph.lowest_common_ancestor(2, 3), Some(1));
    assert_eq!(graph.replay_path(4), vec![1, 2, 3, 4]);
}

#[test]
fn intent_clarifier_asks_only_when_uncertain() {
    let peaked = vec![
        Interpretation::new("fix-speed", 0.9),
        Interpretation::new("fix-memory", 0.1),
    ];
    assert!(!should_clarify(&peaked, 0.5));
    let flat = vec![
        Interpretation::new("fix-speed", 0.33),
        Interpretation::new("fix-memory", 0.33),
        Interpretation::new("fix-startup", 0.34),
    ];
    let questions = vec![Question::new(
        "resource",
        vec![
            vec!["fix-speed".into()],
            vec!["fix-memory".into()],
            vec!["fix-startup".into()],
        ],
    )];
    let (id, gain) = best_question(&flat, &questions).unwrap();
    assert_eq!(id, "resource");
    assert!(gain > 1.0);
}

#[test]
fn museum_warns_before_repeating_a_past_failure() {
    let mut museum = Museum::new();
    museum.record(
        "bash",
        "timeout",
        "compile failed after minutes waiting network",
        0,
    );
    let warnings = museum.warn(&["run bash compile and wait patiently".into()], 1, 0.05);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].signature.contains("compile"));
}

#[test]
fn dreaming_mines_recurring_episodes_into_skills() {
    let episode = |actions: &[&str]| Episode {
        actions: actions.iter().map(|a| a.to_string()).collect(),
        day: 5,
        energy: 1.0,
    };
    let episodes = vec![
        episode(&["search", "read_file", "edit"]),
        episode(&["search", "read_file", "edit"]),
        episode(&["search", "read_file"]),
    ];
    let report = dream(&episodes, 5, 2);
    assert!(
        report
            .skills
            .iter()
            .any(|s| s.sequence == vec!["search".to_string(), "read_file".to_string()])
    );
}

#[test]
fn sliders_and_thermostat_keep_a_bold_posture_calm() {
    let conduct = PreferenceVector::BOLD.conduct();
    assert_eq!(conduct.speculation_branches, 5);
    let mut thermostat = Thermostat::new();
    thermostat.push(Notice::new("build", Urgency::Ambient, "build passed"));
    thermostat.push(Notice::new("agent", Urgency::Urgent, "needs approval"));
    let released = thermostat.release(Activity::DeepTyping);
    assert_eq!(released.len(), 1);
    assert_eq!(thermostat.digest(), vec!["build".to_string()]);
    assert_eq!(classify_flow(&[120, 130, 110, 125]), FlowState::DeepFlow);
}

#[test]
fn apprenticeship_fades_as_mastery_grows() {
    let mut apprentice = Apprentice::new();
    assert_eq!(apprentice.depth("borrow-checker"), Depth::Walkthrough);
    for _ in 0..6 {
        apprentice.observe("borrow-checker", true);
    }
    assert_eq!(apprentice.depth("borrow-checker"), Depth::Silent);
}

#[test]
fn serendipity_spends_a_small_budget_on_tangents() {
    let mut engine = Serendipity::new();
    let items = vec![
        Curiosity::new("forgotten-todo", 0.8, 0.9),
        Curiosity::new("nearby-symbol", 0.6, 0.3),
    ];
    let picked = engine.pick(&items, 1);
    assert_eq!(picked[0].id, "forgotten-todo");
}

#[test]
fn prognostics_and_debt_surface_what_to_touch_first() {
    let events = vec![
        FileEvent {
            path: "src/hot.rs".into(),
            day: 50,
            edits: 8,
            failed_tests: 1,
        },
        FileEvent {
            path: "src/cold.rs".into(),
            day: 1,
            edits: 8,
            failed_tests: 0,
        },
    ];
    let forecasts = forecast(
        &events,
        &[CoChange {
            a: "src/hot.rs".into(),
            b: "src/cold.rs".into(),
            times: 3,
        }],
        50,
        5,
    );
    assert_eq!(forecasts[0].path, "src/hot.rs");

    let items = vec![
        DebtItem::new("young", 100.0, 0.01, 3),
        DebtItem::new("ancient", 40.0, 0.04, 120),
    ];
    assert_eq!(debt_report(&items).items[0].id, "ancient");
}

#[test]
fn skeleton_and_drift_keep_readers_and_docs_honest() {
    let symbols = vec![
        Symbol::new("main", 30, 1.0, true),
        Symbol::new("tiny-helper", 5, 0.9, false),
        Symbol::new("ancient-blob", 500, 0.1, false),
    ];
    let names = skeleton(&symbols, 40, None);
    assert_eq!(names, vec!["main".to_string(), "tiny-helper".to_string()]);

    let claims = vec![Claim {
        doc: "docs/guide.md".into(),
        symbol: "render".into(),
        signature: "fn render()".into(),
        verified_day: 10,
    }];
    let symbols = vec![("render".to_string(), "fn render(ctx: &Ctx)".to_string())];
    let drifts = drift_check(&claims, &symbols, 10);
    assert_eq!(drifts.len(), 1);
    assert_eq!(drifts[0].kind.label(), "signature-changed");
}

#[test]
fn pollination_matches_proven_patterns_to_gaps() {
    let cards = vec![PatternCard {
        name: "retry-with-backoff".into(),
        shape: vec!["retry".into(), "backoff".into(), "timeout".into()],
        tags: vec!["network".into()],
    }];
    let gaps = vec![Gap {
        path: "src/net.rs".into(),
        shape: vec!["retry".into(), "timeout".into(), "socket".into()],
        tags: vec!["network".into()],
    }];
    let proposals = propose(&cards, &gaps, 0.3);
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].gap_path, "src/net.rs");
}

#[test]
fn energy_choreography_defers_background_work_on_low_battery() {
    let jobs = vec![
        Job::new("rebuild-index", 2_000.0, true, false),
        Job::new("answer-user", 100.0, true, true),
    ];
    let power = Power {
        battery_pct: 5,
        plugged: false,
        thermal: Thermal::Cool,
    };
    let plan = choreograph(&jobs, &power);
    assert_eq!(plan.run_now, vec!["answer-user".to_string()]);
    assert_eq!(plan.deferred, vec!["rebuild-index".to_string()]);
}

#[test]
fn sonify_polyphony_presence_and_dwell_cover_the_senses() {
    assert_eq!(cue_for_depth(5).midi, 72);
    assert_eq!(sonify(&["fn a() {", "    x();"]).len(), 2);

    let voices = vec![
        Voice::new("human", Lane::Melody, "src/lib.rs", "editing"),
        Voice::new("sweep", Lane::Percussion, "src", "formatting"),
    ];
    assert_eq!(collisions(&voices).len(), 1);

    let mut presence = Presence::new();
    presence.heartbeat(Ghost::new("ada", "src/lib.rs", 12, "editing", 100));
    assert_eq!(presence.roster(120, 60).len(), 1);
    assert!(presence.roster(500, 60).is_empty());

    let dwell = DwellSample {
        symbol: "render".into(),
        dwell_ms: 3_000,
        selection_len: 0,
        oscillation: 0.0,
    };
    assert_eq!(dwell_infer(&dwell), Some(MicroIntent::Explain));
    assert_eq!(dwell_menu(&dwell)[0], MicroIntent::Explain);
}
