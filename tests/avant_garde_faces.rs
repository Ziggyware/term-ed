//! Integration tests for AV-81 Agent Face Theatre
//! (docs/avant-garde-faces.md) and the eighty-one-feature registry.

use termed::avant::faces::{
    Expression, Role, StageSnapshot, SubSnap, ToolSnap, ToolSnapState, Troupe, lead_cue,
    sub_names,
};
use termed::avant::{FEATURES, by_id, enabled_features};
use termed::config::Preferences;

#[test]
fn registry_now_spans_eighty_one_features() {
    assert_eq!(FEATURES.len(), 81);
    assert_eq!(by_id("AV-81").unwrap().name, "Agent Face Theatre");
    assert!(by_id("AV-82").is_none());
    let mut prefs = Preferences::default();
    prefs.avant.disabled = vec!["AV-81".into()];
    assert_eq!(enabled_features(&prefs.avant).len(), 80);
    prefs.validate().unwrap();
    prefs.avant.disabled = vec!["AV-82".into()];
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
