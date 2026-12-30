//! Public-API smoke tests for the everyday-utility continuation
//! (AV-41..AV-60): user-owned macros, input surfaces, notes/memory,
//! capture/focus, files/projects, and workspace contexts.

use std::collections::BTreeMap;

use termed::avant::anchored::{AnchoredNote, EditOp, NoteBook};
use termed::avant::clipboard_ring::{ClipboardRing, Transform, transform};
use termed::avant::errtranslate::explain;
use termed::avant::focus::{FocusSprint, SprintEvent};
use termed::avant::frecency::Frecency;
use termed::avant::gestures::{StrokeTemplate, recognize};
use termed::avant::harvest::{LinkKind, harvest};
use termed::avant::inbox::Inbox;
use termed::avant::keymap::{Binding, find_conflicts, find_shadows, suggest};
use termed::avant::links::{LinkGraph, Note};
use termed::avant::macros::{MacroDef, MacroStep, expand as expand_macro, required_variables};
use termed::avant::reading::ReadingProfile;
use termed::avant::reading_queue::{QueueItem, QueuePriority, ReadingQueue, estimate_minutes};
use termed::avant::recall::{Card, Deck, Grade};
use termed::avant::releases::{Bump, CommitRef, compose, suggest_bump};
use termed::avant::rename::{RenameRequest, plan as rename_plan};
use termed::avant::snippets::{apply_tabstop_edit, expand as expand_snippet};
use termed::avant::tabsets::{RestoreMode, TabSnapshot, TabsetLibrary, plan_restore};
use termed::avant::voice::parse as parse_voice;
use termed::avant::worktrees::{cleanup_candidates, parse_porcelain, plan_add, switchable};
use termed::avant::{FEATURES, by_id, enabled_features};
use termed::config::Preferences;

#[test]
fn registry_now_spans_eighty_three_features() {
    assert_eq!(FEATURES.len(), 83);
    assert_eq!(by_id("AV-41").unwrap().name, "Personal Macro Deck");
    assert_eq!(by_id("AV-60").unwrap().name, "Context Link Harvester");
    assert_eq!(by_id("AV-61").unwrap().name, "API Surface Cartographer");
    assert_eq!(
        by_id("AV-80").unwrap().name,
        "Transcript-to-Tasks Extractor"
    );
    assert_eq!(by_id("AV-81").unwrap().name, "Agent Face Theatre");
    assert_eq!(by_id("AV-82").unwrap().name, "Paper Post Couriers");
    assert_eq!(by_id("AV-83").unwrap().name, "Ultra Luxe Demoscene");
    assert!(by_id("AV-84").is_none());
    let mut prefs = Preferences::default();
    prefs.avant.disabled = vec!["AV-52".into()];
    assert_eq!(enabled_features(&prefs.avant).len(), 82);
    prefs.validate().unwrap();
}

#[test]
fn macros_expand_and_keymaps_avoid_shadows() {
    let macro_def = MacroDef {
        name: "rename-everywhere".to_string(),
        description: String::new(),
        steps: vec![
            MacroStep::new("find-references", &["${symbol}"]),
            MacroStep::new("replace-in-files", &["${symbol}", "${replacement}"]),
        ],
    };
    assert_eq!(
        required_variables(&macro_def),
        vec!["replacement".to_string(), "symbol".to_string()]
    );
    let vars: BTreeMap<String, String> = [
        ("symbol".to_string(), "old".to_string()),
        ("replacement".to_string(), "new".to_string()),
    ]
    .into_iter()
    .collect();
    let plan = expand_macro(&macro_def, &vars).unwrap();
    assert_eq!(plan[1].args, vec!["old".to_string(), "new".to_string()]);

    let bindings = vec![
        Binding::new("save", "Ctrl+S"),
        Binding::new("save-copy", "s+ctrl"),
        Binding::new("prefix", "ctrl+k"),
        Binding::new("sequence", "ctrl+k s"),
    ];
    assert_eq!(find_conflicts(&bindings).len(), 1);
    assert_eq!(
        find_shadows(&bindings),
        vec![("prefix".to_string(), "sequence".to_string())]
    );
    let existing = vec![
        Binding::new("save", "ctrl+s"),
        Binding::new("quit", "ctrl+q"),
    ];
    assert_eq!(
        suggest(&existing, &["ctrl+s", "ctrl+e"]).as_deref(),
        Some("ctrl+e")
    );
}

#[test]
fn gestures_reading_and_voice_are_input_surfaces() {
    let right: Vec<(f32, f32)> = (0..10).map(|i| (200.0 + i as f32 * 7.0, 9.0)).collect();
    let left: Vec<(f32, f32)> = (0..10).map(|i| (290.0 - i as f32 * 7.0, 9.0)).collect();
    let templates = vec![
        StrokeTemplate::new("next", (0..10).map(|i| (i as f32 * 10.0, 0.0)).collect()),
        StrokeTemplate::new(
            "previous",
            (0..10).map(|i| (90.0 - i as f32 * 10.0, 0.0)).collect(),
        ),
    ];
    assert_eq!(recognize(&right, &templates).unwrap().0, "next");
    assert_eq!(recognize(&left, &templates).unwrap().0, "previous");

    let lens = ReadingProfile::new(0.5, 0).apply("hello world");
    assert_eq!(lens, "**hel**lo **wor**ld");

    let cmd = parse_voice("um please rename symbol to widget").unwrap();
    assert_eq!(cmd.intent, "rename.symbol");
    assert_eq!(cmd.slots.get("name").map(|s| s.as_str()), Some("widget"));
}

#[test]
fn clipboard_snippets_notes_links_and_errors_compose() {
    let mut ring = ClipboardRing::new(10);
    ring.push("plain note".to_string(), 1);
    ring.push("fn go() {}".to_string(), 2);
    assert_eq!(ring.paste_candidate("rs").unwrap().text, "fn go() {}");
    assert_eq!(ring.paste_candidate("md").unwrap().text, "plain note");
    assert_eq!(transform("b\na", Transform::SortLines), "a\nb");

    let snippet = expand_snippet("$1 + $1 = $2", &BTreeMap::new());
    assert_eq!(apply_tabstop_edit(&snippet, 1, "x"), "x + x = ");

    let mut book = NoteBook::new();
    book.add(AnchoredNote::new("n", "src/a.rs", 10, "watch"));
    book.apply_to_file("src/a.rs", &EditOp::InsertLines { at: 2, count: 3 });
    assert_eq!(book.get("n").unwrap().line, 13);

    let graph = LinkGraph::build(&[
        Note::new("Parser", "see [[Lexer]] and [[AST]]"),
        Note::new("Lexer", "feeds [[Parser]]"),
    ]);
    assert_eq!(graph.backlinks("Parser"), vec!["Lexer".to_string()]);
    assert_eq!(
        graph.broken_links(),
        &[("Parser".to_string(), "AST".to_string())]
    );

    let mut frecency = Frecency::new();
    frecency.record("save", 1);
    frecency.record("quit", 99);
    assert_eq!(frecency.rank(100, 10)[0].0, "quit");

    let explained = explain("error[E0308]: mismatched types\n --> src/main.rs:42:5");
    assert_eq!(explained.code.as_deref(), Some("E0308"));
    assert_eq!(explained.location.as_deref(), Some("main.rs:42"));
}

#[test]
fn recall_inbox_focus_and_reading_queue_run_the_day() {
    let mut deck = Deck::new();
    deck.add(Card::new("save-all", "Save all files?", "Ctrl+K S", 0));
    assert_eq!(
        deck.review("save-all", Grade::Good, 0)
            .unwrap()
            .interval_days,
        1
    );
    assert_eq!(
        deck.review("save-all", Grade::Good, 1)
            .unwrap()
            .interval_days,
        6
    );
    assert_eq!(deck.due_count(1), 0);
    assert_eq!(deck.due_count(7), 1);

    let mut inbox = Inbox::new();
    let (urgent, _) = inbox.capture("URGENT outage", 1);
    let (task, _) = inbox.capture("TODO write docs", 1);
    let (low, _) = inbox.capture("someday polish", 1);
    inbox.snooze(&low, 5);
    let next: Vec<&str> = inbox.next(3, 10).iter().map(|i| i.id.as_str()).collect();
    assert_eq!(next, vec![urgent.as_str(), task.as_str()]);

    let mut sprint = FocusSprint::new("tests", 25, 5, 2);
    assert_eq!(
        sprint.tick(25),
        vec![SprintEvent::BreakStarted { cycle: 1 }]
    );
    sprint.park_distraction("check email");
    assert_eq!(sprint.distractions.len(), 1);

    assert_eq!(estimate_minutes(&"word ".repeat(400), 200), 2);
    let mut queue = ReadingQueue::new();
    queue.enqueue(QueueItem::new("memo", "Memo", "memo.md", 5, 1).priority(QueuePriority::High));
    queue.enqueue(QueueItem::new("huge", "Huge", "huge.md", 300, 1).priority(QueuePriority::Low));
    assert_eq!(queue.suggested(2)[0].id, "memo");
    assert!(queue.set_progress("memo", 1.0));
    assert_eq!(queue.total_remaining_minutes(), 300);
}

#[test]
fn renames_releases_tabsets_worktrees_and_harvest_plan_safely() {
    let swap = rename_plan(
        &[
            RenameRequest::new("a.txt", "b.txt"),
            RenameRequest::new("b.txt", "a.txt"),
        ],
        &["a.txt", "b.txt"],
        true,
    );
    assert!(swap.is_valid(), "{:?}", swap.problems);
    assert_eq!(swap.steps.len(), 3);

    let notes = compose(
        "v2.0.0",
        &[
            CommitRef::new("abc1234", "feat(api)!: remove v1 endpoints"),
            CommitRef::new("def5678", "fix: guard the null path"),
        ],
    );
    assert!(notes.contains("## Breaking Changes"));
    assert!(notes.contains("remove v1 endpoints"));
    assert_eq!(suggest_bump(&["feat!: x"]), Bump::Major);

    let mut library = TabsetLibrary::new();
    let set = library.save(
        "review",
        vec![
            TabSnapshot::new("src/a.rs", 10, 0),
            TabSnapshot::new("gone.rs", 1, 0),
        ],
        Some("gone.rs".to_string()),
        5,
    );
    let plan = plan_restore(&set, &["src/a.rs"], &["scratch.txt"], RestoreMode::Replace);
    assert_eq!(plan.open.len(), 1);
    assert_eq!(plan.missing, vec!["gone.rs".to_string()]);
    assert_eq!(plan.active_path.as_deref(), Some("src/a.rs"));
    assert_eq!(plan.close_others, vec!["scratch.txt".to_string()]);

    let trees = parse_porcelain(
        "worktree /repo/main\nHEAD aaaa\nbranch refs/heads/main\n\nworktree /repo/gone\nHEAD bbbb\ndetached\nprunable\n",
    );
    assert_eq!(switchable(&trees, "/repo/main").len(), 1);
    assert_eq!(cleanup_candidates(&trees).len(), 1);
    let add = plan_add(&trees, "/repo/new", "hotfix", true);
    assert!(add.is_valid());
    assert_eq!(add.argv()[3], "-b");

    let found = harvest("see https://example.com/docs and src/main.rs:42:5; ping ana@example.com");
    let kinds: Vec<LinkKind> = found.iter().map(|l| l.kind).collect();
    assert!(kinds.contains(&LinkKind::Url));
    assert!(kinds.contains(&LinkKind::FileLine));
    assert!(kinds.contains(&LinkKind::Email));
    let file_line = found.iter().find(|l| l.kind == LinkKind::FileLine).unwrap();
    assert_eq!(file_line.target_line, Some(42));
}
