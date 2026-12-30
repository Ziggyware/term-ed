//! Integration tests for AV-81 Agent Face Theatre
//! (docs/avant-garde-faces.md) and the eighty-three-feature registry.

use termed::avant::faces::{
    Expression, HealthBand, HealthInputs, Role, StageSnapshot, SubSnap, SystemMood, ToolSnap,
    ToolSnapState, Troupe, agent_health, lead_cue, sub_names, system_mood_for,
};
use termed::avant::{FEATURES, by_id, enabled_features};
use termed::config::Preferences;

#[test]
fn registry_now_spans_eighty_three_features() {
    assert_eq!(FEATURES.len(), 83);
    assert_eq!(by_id("AV-81").unwrap().name, "Agent Face Theatre");
    assert_eq!(by_id("AV-82").unwrap().name, "Paper Post Couriers");
    assert_eq!(by_id("AV-83").unwrap().name, "Ultra Luxe Demoscene");
    assert!(by_id("AV-84").is_none());
    let mut prefs = Preferences::default();
    prefs.avant.disabled = vec!["AV-81".into()];
    assert_eq!(enabled_features(&prefs.avant).len(), 82);
    prefs.validate().unwrap();
    prefs.avant.disabled = vec!["AV-84".into()];
    assert!(prefs.validate().is_err());
}

fn tool(id: &str, kind: &str, state: ToolSnapState) -> ToolSnap {
    ToolSnap {
        id: id.into(),
        kind: kind.into(),
        state,
    }
}

#[test]
fn a_full_turn_plays_across_the_stage() {
    let mut troupe = Troupe::new("termed");
    let base = || StageSnapshot {
        working: true,
        ..StageSnapshot::default()
    };

    // Pondering over the prompt.
    let mut snap = base();
    snap.thought_streaming = true;
    let stage = troupe.sync(&snap, 1.0);
    assert_eq!(stage.frames[0].expression, Expression::Thinking);
    assert!(stage.frames[0].cue.contains("pondering"));

    // Reporting the findings.
    let mut snap = base();
    snap.message_streaming = true;
    let stage = troupe.sync(&snap, 1.5);
    assert_eq!(stage.frames[0].expression, Expression::Speaking);

    // Hands on tools, plan ticking alongside.
    let mut snap = base();
    snap.tool = Some(tool("t1", "read", ToolSnapState::Running));
    snap.plan = Some((1, 4, Some(1)));
    let stage = troupe.sync(&snap, 2.0);
    assert_eq!(stage.frames[0].expression, Expression::Working);
    assert_eq!(stage.frames[0].prop, "⌕");
    assert!(stage.frames[0].cue.contains("plan 1/4"));

    // A delegated helper joins the cast while the lead edits.
    snap.tool = Some(tool("t1", "edit", ToolSnapState::Running));
    snap.subagents.push(SubSnap {
        id: "d1".into(),
        name: "reviewer".into(),
        state: ToolSnapState::Running,
        ..Default::default()
    });
    let stage = troupe.sync(&snap, 3.0);
    assert_eq!(stage.frames.len(), 2);
    assert_eq!(stage.frames[0].role, Role::Lead);
    assert_eq!(stage.frames[1].name, "reviewer");
    assert_eq!(stage.frames[1].expression, Expression::Working);
    assert_eq!(sub_names(&snap), vec!["reviewer".to_string()]);

    // The edit lands: celebration. The helper finishes: its own bow.
    snap.tool = Some(tool("t1", "edit", ToolSnapState::Done));
    snap.subagents[0].state = ToolSnapState::Done;
    let stage = troupe.sync(&snap, 4.0);
    assert_eq!(stage.frames[0].expression, Expression::Celebrating);
    assert!(
        stage
            .frames
            .iter()
            .any(|f| f.name == "reviewer" && f.expression == Expression::Celebrating)
    );

    // Plan completes as the turn ends: once the celebration fades
    // (2.2s), pride takes the stage, cue included.
    let mut snap = StageSnapshot {
        plan: Some((4, 4, None)),
        ..StageSnapshot::default()
    };
    snap.tool = Some(tool("t1", "edit", ToolSnapState::Done));
    let stage = troupe.sync(&snap, 6.5);
    assert_eq!(stage.frames[0].expression, Expression::Proud);
    assert!(stage.frames[0].cue.contains("plan complete"));
}

#[test]
fn trouble_plays_worried_then_alert() {
    let mut troupe = Troupe::new("agent");
    let mut snap = StageSnapshot {
        working: true,
        tool: Some(tool("t1", "execute", ToolSnapState::Running)),
        ..StageSnapshot::default()
    };
    troupe.sync(&snap, 1.0);
    snap.tool = Some(tool("t1", "execute", ToolSnapState::Failed));
    let stage = troupe.sync(&snap, 2.0);
    assert_eq!(stage.frames[0].expression, Expression::Worried);
    assert!(stage.frames[0].cue.contains("oh no"));

    // Permission request overrides: the face waits on the user.
    snap.awaiting_permission = true;
    let stage = troupe.sync(&snap, 2.5);
    assert_eq!(stage.frames[0].expression, Expression::Alert);
    assert_eq!(stage.frames[0].prop, "?");

    // Stateless cue helper agrees with the staged performance.
    snap.awaiting_permission = false;
    snap.tool = Some(tool("t2", "search", ToolSnapState::Running));
    assert_eq!(lead_cue(&snap), "searching…");
}

#[test]
fn animation_is_deterministic_per_tick() {
    let snap = StageSnapshot {
        working: true,
        message_streaming: true,
        ..StageSnapshot::default()
    };
    let mut a = Troupe::new("agent");
    let mut b = Troupe::new("agent");
    for tick in [1.0, 1.37, 2.9, 4.14159] {
        assert_eq!(a.sync(&snap, tick), b.sync(&snap, tick));
    }
    // ...but the mouth moves between ticks.
    let faces: Vec<String> = [1.0, 1.21, 1.42, 1.63]
        .iter()
        .map(|t| Troupe::new("agent").sync(&snap, *t).frames[0].face.clone())
        .collect();
    assert!(faces.iter().any(|f| f.contains('o')), "{faces:?}");
}

#[test]
fn system_status_events_take_the_stage() {
    // The classifier the panel feeds from Agent::status_text: real
    // status strings emitted by the engine, in precedence order.
    assert_eq!(
        system_mood_for(
            false,
            "Still waiting for first token from Local ONNX (m) — 30s. \
             The server may still be loading/downloading the model…"
        ),
        Some(SystemMood::Stalled)
    );
    assert_eq!(
        system_mood_for(false, "Querying Local ONNX (m) — waiting for first token…"),
        Some(SystemMood::Waiting)
    );
    assert_eq!(
        system_mood_for(false, "Starting local ONNX server on this machine…"),
        Some(SystemMood::Starting)
    );
    assert_eq!(system_mood_for(false, "Streaming reply from termed…"), None);

    // The lead's face holds each mood while the status stands.
    let mut troupe = Troupe::new("termed");
    let snap = |system: SystemMood| StageSnapshot {
        working: true,
        system: Some(system),
        ..StageSnapshot::default()
    };
    let stage = troupe.sync(&snap(SystemMood::Waiting), 1.0);
    assert_eq!(stage.frames[0].expression, Expression::Thinking);
    assert!(stage.frames[0].cue.contains("waiting for first token"));
    let stage = troupe.sync(&snap(SystemMood::Stalled), 31.0);
    assert_eq!(stage.frames[0].expression, Expression::Worried);
    assert!(stage.frames[0].cue.contains("stalled"));
    // Sub-agents are not dragged into the lead's system moods.
    let mut with_sub = snap(SystemMood::Stalled);
    with_sub.subagents.push(SubSnap {
        id: "s1".into(),
        name: "helper".into(),
        state: ToolSnapState::Running,
        ..Default::default()
    });
    let stage = troupe.sync(&with_sub, 32.0);
    assert_eq!(stage.frames[0].expression, Expression::Worried);
    assert_eq!(stage.frames[1].expression, Expression::Working);
}

#[test]
fn agent_health_tracks_outcomes_and_deadlines() {
    // Pure blend: outcomes dominate, deadlines drain, expiry fails.
    let h = |successes: u64, failures: u64, frac: Option<f64>| {
        agent_health(&HealthInputs {
            successes,
            failures,
            deadline_frac: frac,
        })
    };
    assert_eq!(h(0, 0, None).band, HealthBand::Healthy);
    assert_eq!(h(8, 2, None).score, 87); // 0.65*80 + 35
    assert_eq!(h(5, 5, None).band, HealthBand::Degraded); // partial working
    assert_eq!(h(0, 4, None).band, HealthBand::Failing);
    assert_eq!(h(9, 0, Some(0.0)).band, HealthBand::Failing); // expired caps
    assert!(h(9, 0, Some(0.2)).score < h(9, 0, Some(0.9)).score); // time drains

    // On stage: collapsed outcomes worry the lead and tint the cue
    // with the heart meter; a sub-agent's own health rides along.
    let mut troupe = Troupe::new("termed");
    let mut snap = StageSnapshot {
        working: true,
        lead_health: HealthInputs {
            successes: 0,
            failures: 6,
            deadline_frac: None,
        },
        ..StageSnapshot::default()
    };
    snap.subagents.push(SubSnap {
        id: "s1".into(),
        name: "helper".into(),
        state: ToolSnapState::Running,
        health: HealthInputs {
            successes: 3,
            failures: 3,
            deadline_frac: Some(0.5),
        },
    });
    let stage = troupe.sync(&snap, 1.0);
    assert_eq!(stage.frames[0].expression, Expression::Worried);
    assert_eq!(stage.frames[0].health.band, HealthBand::Failing);
    assert!(stage.frames[0].cue.contains('♥') || stage.frames[0].cue.contains('♡'));
    // Sub: 0.65*50 + 0.35*50 = 50 → degraded, suffix in its cue.
    assert_eq!(stage.frames[1].health.band, HealthBand::Degraded);
    assert_eq!(stage.frames[1].health.score, 50);
    assert!(stage.frames[1].cue.contains('%'), "{}", stage.frames[1].cue);
}
