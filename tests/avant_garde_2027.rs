//! Public-API smoke tests for the 2027 continuation (AV-21..AV-40).

use std::collections::BTreeMap;

use termed::avant::auction::{Bid, run_auction};
use termed::avant::bitplan::{Layer, plan as bit_plan};
use termed::avant::conformal::{ConformalSet, prediction_set};
use termed::avant::constrained::aep_header_dfa;
use termed::avant::crdt::Replica;
use termed::avant::ddmin::ddmin;
use termed::avant::dependency::{DefUse, backward_slice, taint};
use termed::avant::dpp::greedy_dpp;
use termed::avant::egraph::EGraph;
use termed::avant::federated::{ZcdpAccountant, release_sum};
use termed::avant::harvester::{Trace, harvest};
use termed::avant::intent_merge::{MergeOutcome, Prefer, merge as intent_merge};
use termed::avant::intervals::{Interval, Op, Operand, Stmt, WarnKind, run as run_intervals};
use termed::avant::invariants::{InvariantKind, Sample, mine as mine_invariants};
use termed::avant::movediff::move_diff;
use termed::avant::paged_kv::PagedKv;
use termed::avant::pheromone::Trails;
use termed::avant::preference::BradleyTerry;
use termed::avant::sbfl::{Execution, ochiai_ranking};
use termed::avant::synthesis::{Component, Ty, synthesize};
use termed::avant::{by_id, enabled_features};
use termed::config::Preferences;

#[test]
fn registry_now_spans_eighty_three_features() {
    assert_eq!(by_id("AV-21").unwrap().name, "Paged KV Cache Allocator");
    assert_eq!(
        by_id("AV-40").unwrap().name,
        "Federated Exchange (zCDP Accountant)"
    );
    let mut prefs = Preferences::default();
    prefs.avant.disabled = vec!["AV-35".into()];
    assert_eq!(enabled_features(&prefs.avant).len(), 82);
    prefs.validate().unwrap();
}

#[test]
fn paged_kv_shares_then_copies_on_write() {
    let mut kv = PagedKv::new(16, 4);
    let block = kv.alloc().unwrap();
    assert!(kv.append(block, 16));
    assert!(kv.register_full(block, 42));
    assert!(kv.retain(block));
    let private = kv.write(block, Some(43)).unwrap();
    assert_ne!(private, block);
    assert_eq!(kv.lookup(43), Some(private));
    assert_eq!(kv.refs_of(block), Some(1));
}

#[test]
fn constrained_dfa_masks_illegal_continuations() {
    let dfa = aep_header_dfa();
    assert!(dfa.accepts("+ src/main.rs:420"));
    assert!(!dfa.accepts("+ src/main.rs:"));
    let mask = dfa.vocab_mask(dfa.start(), &[(1, '+'), (2, 'x'), (3, '!')]);
    assert_eq!(mask, vec![1, 3]);
}

#[test]
fn egraph_simplifies_and_unifies() {
    let mut g = EGraph::new();
    let (x, y, z) = (g.var("x"), g.var("y"), g.var("z"));
    let xy = g.add(x, y);
    let expr = g.add(xy, z);
    let yx = g.add(y, x);
    let regrouped = g.add(z, yx);
    let zero = g.constant(0);
    let with_zero = g.add(expr, zero);
    g.saturate(20);
    assert!(g.same_class(expr, regrouped));
    assert_eq!(g.extract(with_zero), g.extract(expr));
    assert!(g.extract(with_zero).unwrap().contains("x"));
}

#[test]
fn synthesis_builds_typed_programs() {
    let int = Ty::atom("Int");
    let lib = vec![
        Component::nullary("one", int.clone(), 1),
        Component::new("inc", vec![int.clone()], int.clone(), 2),
        Component::new("plus", vec![int.clone(), int.clone()], int, 3),
    ];
    let sols = synthesize(&Ty::atom("Int"), &lib, 3);
    assert!(sols.iter().any(|s| s.expr == "plus(one, one)"));
    assert!(sols.iter().any(|s| s.expr == "inc(inc(one))"));
}

#[test]
fn ddmin_shrinks_a_failing_trace() {
    let lines: Vec<String> = (0..20).map(|i| format!("line-{i}")).collect();
    let minimal = ddmin(&lines, &|input: &[String]| {
        input.iter().any(|l| l == "line-3") && input.iter().any(|l| l == "line-17")
    });
    assert_eq!(minimal, vec!["line-3".to_string(), "line-17".to_string()]);
}

#[test]
fn invariants_and_intervals_surface_program_facts() {
    let samples = vec![
        Sample {
            point: "p".into(),
            var: "n".into(),
            value: 7,
        },
        Sample {
            point: "p".into(),
            var: "n".into(),
            value: 7,
        },
        Sample {
            point: "p".into(),
            var: "n".into(),
            value: 7,
        },
    ];
    let mined = mine_invariants(&samples, &[], 2);
    assert!(mined.iter().any(|i| i.kind == InvariantKind::Constant(7)));

    let stmts = vec![
        Stmt::binop("y", Op::Mul, Operand::Var("x".into()), Operand::Const(3)),
        Stmt::binop("q", Op::Div, Operand::Const(10), Operand::Var("d".into())),
    ];
    let mut inputs = BTreeMap::new();
    inputs.insert("x".to_string(), Interval::new(1, 10));
    inputs.insert("d".to_string(), Interval::new(-1, 2));
    let (env, warnings) = run_intervals(&stmts, &inputs);
    assert_eq!(env["y"], Interval::new(3, 30));
    assert!(
        warnings
            .iter()
            .any(|w| w.kind == WarnKind::DivByZeroPossible)
    );
}

#[test]
fn dependency_lens_slices_and_taints() {
    let program = vec![
        DefUse::new(&["a"], &["input"]),
        DefUse::new(&["b"], &["a"]),
        DefUse::new(&["noise"], &["clock"]),
        DefUse::new(&["out"], &["b"]),
    ];
    let slice = backward_slice(&program, &["out".into()], 3);
    assert_eq!(slice, std::collections::BTreeSet::from([0, 1, 3]));
    let hits = taint(&program, &["input".into()], &["out".into()]);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].sink, "out");
}

#[test]
fn crdt_replicas_converge_after_exchange() {
    let mut a = Replica::new(1);
    let mut b = Replica::new(2);
    let start: Vec<_> = "ab".chars().map(|c| a.push(c)).collect();
    for op in &start {
        b.apply(op.clone());
    }
    let head = a.visible_ids()[0];
    let op_a = a.insert_after(Some(head), 'X');
    let op_b = b.insert_after(Some(head), 'Y');
    a.apply(op_b);
    b.apply(op_a);
    assert_eq!(a.value(), "aXbY");
    assert_eq!(b.value(), "aXbY");
}

#[test]
fn collective_intelligence_assigns_signals_and_rewards() {
    let bids = vec![
        Bid::new("reviewer", 0.9, 0.2, 0.1),
        Bid::new("worker", 0.7, 0.1, 0.05),
    ];
    let award = run_auction(&bids, 1.0, 0.5, 0.5, 0.0).unwrap();
    assert_eq!(award.winner, "reviewer");
    assert!((award.payment - 0.625).abs() < 1e-5);

    let mut trails = Trails::new();
    trails.deposit("proven", 2.0);
    let biased = trails.bias(
        &[("proven".to_string(), 0.4), ("new".to_string(), 0.9)],
        0.5,
    );
    assert_eq!(biased[0].0, "proven");

    let outcomes: Vec<(String, String)> = (0..10)
        .map(|_| ("terse".to_string(), "verbose".to_string()))
        .collect();
    let model = BradleyTerry::from_outcomes(&outcomes, 0.5);
    assert_eq!(model.ranking()[0].0, "terse");
}

#[test]
fn guarantees_hold_for_sets_merges_and_moves() {
    let set = ConformalSet::calibrate(&(1..=10).map(|i| i as f32).collect::<Vec<_>>(), 0.5);
    let kept = prediction_set(&[("ok", 2.0), ("bad", 9.0)], &set);
    assert_eq!(kept, vec!["ok"]);

    let base: BTreeMap<String, String> =
        [("f".to_string(), "old".to_string())].into_iter().collect();
    let ours: BTreeMap<String, String> = [("f".to_string(), "ours".to_string())]
        .into_iter()
        .collect();
    let theirs: BTreeMap<String, String> = [("f".to_string(), "theirs".to_string())]
        .into_iter()
        .collect();
    let outcome: MergeOutcome = intent_merge(&base, &ours, &theirs, Prefer::MarkConflict);
    assert_eq!(outcome.conflicts, vec!["f".to_string()]);

    let old: Vec<String> = [
        "fn header() {",
        "    render_title_bar(window);",
        "}",
        "fn footer() {",
        "    render_status_line(window);",
        "}",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let new: Vec<String> = [
        "fn footer() {",
        "    render_statusbar(window);",
        "}",
        "fn header() {",
        "    render_title_bar(window);",
        "}",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let diff = move_diff(&old, &new, 0.3);
    assert_eq!(diff.moves.len(), 1);
    assert_eq!(diff.moves[0].from, 4);
}

#[test]
fn diversity_harvest_spectrum_and_plans_compose() {
    let picked = greedy_dpp(
        &[1.0, 0.99, 0.9],
        &[vec![1.0, 0.0], vec![1.0, 0.0], vec![0.0, 1.0]],
        2,
    );
    assert_eq!(picked, vec![0, 2]);

    let traces = vec![
        Trace {
            instruction: "fix a".into(),
            response: "done".into(),
            success: true,
            steps: 2,
        },
        Trace {
            instruction: "fix a".into(),
            response: "done".into(),
            success: true,
            steps: 2,
        },
        Trace {
            instruction: "break".into(),
            response: "boom".into(),
            success: false,
            steps: 9,
        },
    ];
    let harvest = harvest(&traces, 0.0);
    assert_eq!(harvest.pairs.len(), 1);
    assert_eq!(harvest.skipped_duplicate, 1);
    assert_eq!(harvest.skipped_failed, 1);

    let execs = vec![
        Execution::new("t1", false, &["a", "b"]),
        Execution::new("t2", false, &["a"]),
        Execution::new("t3", true, &["b", "c"]),
    ];
    // a: ef2 ep0 -> 1.0 ; b: ef1 ep1 -> 0.5
    let ranking = ochiai_ranking(&execs);
    assert_eq!(ranking[0].0, "a");
    assert!((ranking[0].1 - 1.0).abs() < 1e-6);

    let layers = vec![
        Layer::new("embed", 100.0, 0.9),
        Layer::new("mlp", 400.0, 0.1),
    ];
    // Top rung: 1000 MB. Budget 700 forces the tolerant layer down.
    let plan = bit_plan(&layers, &[16, 8, 4], 700.0, 10.0);
    let bits: BTreeMap<&str, u32> = plan.bits.iter().map(|(n, b)| (n.as_str(), *b)).collect();
    assert_eq!(bits["embed"], 16);
    assert_eq!(bits["mlp"], 8);

    let mut accountant = ZcdpAccountant::new(1.0);
    assert!(accountant.spend(0.5));
    assert!(!accountant.spend(0.6));
    assert!((release_sum(&[10.0, -10.0], 2.0, 3.0, 0.0)).abs() < 1e-12);
}
