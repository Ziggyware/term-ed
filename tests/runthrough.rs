//! Robust runthrough: every screen/popup rendered at several sizes,
//! navigated row by row, fuzzed with seeded keys, plus performance
//! budgets with generous ceilings (measured values printed with
//! `--nocapture`). See docs/testing.md.

mod common;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use termed::app::{App, PaletteMode};
use termed::commands::Command;

fn project(tag: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "termed-runthrough-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn key(app: &mut App, code: KeyCode) {
    app.handle_event(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
}

fn render(app: &mut App, w: u16, h: u16) -> String {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| termed::ui::draw(f, app, true)).unwrap();
    let buf = t.backend().buffer().clone();
    (0..h)
        .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

const SIZES: [(u16, u16); 4] = [(80, 24), (200, 60), (40, 10), (120, 40)];

#[test]
fn every_screen_renders_and_navigates() {
    if common::isolate("every_screen_renders_and_navigates") {
        return;
    }
    let root = project("screens");
    std::fs::write(
        root.join("main.rs"),
        "fn main() {\n    println!(\"hi\");\n}\n",
    )
    .unwrap();
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
    let mut app = App::new(
        root.clone(),
        vec![root.join("main.rs")],
        "Visual Studio Dark",
        false,
    );

    // Editor + explorer + agent panel at every size.
    for (w, h) in SIZES {
        let screen = render(&mut app, w, h);
        assert!(
            screen.contains("main.rs") || w < 60,
            "editor renders at {w}x{h}"
        );
    }
    app.run(Command::AgentToggle);
    for (w, h) in SIZES {
        render(&mut app, w, h);
    }
    app.run(Command::AgentToggle);

    // Every palette screen: open, render all sizes, walk every row,
    // resize mid-open, close with Esc.
    let modes = [
        PaletteMode::Commands,
        PaletteMode::Files,
        PaletteMode::Themes,
        PaletteMode::Languages,
        PaletteMode::Settings,
        PaletteMode::AgentSettings,
        PaletteMode::SubAgents,
        PaletteMode::Skills,
        PaletteMode::Plugins,
        PaletteMode::Backends,
        PaletteMode::AgentPicker,
        PaletteMode::GotoLine,
    ];
    for mode in modes {
        app.open_palette(mode);
        for (w, h) in SIZES {
            let screen = render(&mut app, w, h);
            assert!(!screen.trim().is_empty(), "{mode:?} blank at {w}x{h}");
        }
        // Navigate: Down through rows (bounded), PgDn, End-ish, Up.
        let rows = app.palette.as_ref().map(|p| p.filtered.len()).unwrap_or(0);
        for _ in 0..rows.min(120) {
            key(&mut app, KeyCode::Down);
        }
        render(&mut app, 80, 24);
        key(&mut app, KeyCode::PageDown);
        key(&mut app, KeyCode::PageUp);
        for _ in 0..5 {
            key(&mut app, KeyCode::Up);
        }
        render(&mut app, 40, 10);
        key(&mut app, KeyCode::Esc);
        // Themes Esc restores; others close. Either way no panic and
        // the editor still renders.
        render(&mut app, 80, 24);
        app.palette = None;
    }

    // Find / replace / search panels.
    app.run(Command::Find);
    render(&mut app, 80, 24);
    key(&mut app, KeyCode::Esc);
    app.run(Command::FindInFiles);
    render(&mut app, 80, 24);
    key(&mut app, KeyCode::Esc);
    app.run(Command::ContextMenu);
    render(&mut app, 80, 24);
    key(&mut app, KeyCode::Esc);
    // IntelliSense popups with injected state.
    app.lsp.hover = Some(termed::intellisense::HoverState {
        text: "fn main() — entry point".into(),
        line: 0,
        col: 0,
    });
    let screen = render(&mut app, 100, 30);
    assert!(screen.contains("Hover"), "hover popup renders");
    app.lsp.hover = None;
    app.lsp.signature = Some("fn add(a: i32, b: i32)".into());
    render(&mut app, 100, 30);
    app.lsp.signature = None;
    app.run(Command::Problems);
    render(&mut app, 80, 24);
    app.palette = None;
}

#[test]
fn config_screens_every_row_selectable_with_description() {
    if common::isolate("config_screens_every_row_selectable_with_description") {
        return;
    }
    let root = project("config");
    let mut app = App::new(root, vec![], "Visual Studio Dark", false);
    for mode in [
        PaletteMode::Settings,
        PaletteMode::AgentSettings,
        PaletteMode::Backends,
    ] {
        app.open_palette(mode);
        let (items, hints) = {
            let p = app.palette.as_ref().unwrap();
            (p.items.clone(), p.hints.clone())
        };
        assert_eq!(items.len(), hints.len(), "{mode:?} rows/hints drift");
        for (i, (item, hint)) in items.iter().zip(&hints).enumerate() {
            assert!(!item.is_empty(), "{mode:?} row {i} empty label");
            assert!(
                !hint.is_empty(),
                "{mode:?} row {i} ({item}) empty description"
            );
            app.palette.as_mut().unwrap().selected = i;
            render(&mut app, 110, 30);
        }
        app.palette = None;
    }
}

#[test]
fn seeded_key_fuzz_no_panic() {
    if common::isolate("seeded_key_fuzz_no_panic") {
        return;
    }
    let root = project("fuzz");
    std::fs::write(root.join("a.rs"), "fn a() { let x = 1; }\n".repeat(50)).unwrap();
    let mut app = App::new(
        root.clone(),
        vec![root.join("a.rs")],
        "Visual Studio Dark",
        false,
    );
    // xorshift64*, fixed seed: deterministic across runs/platforms.
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        state.wrapping_mul(0x2545_F491_4F6C_DD1D)
    };
    let codes = [
        KeyCode::Char('a'),
        KeyCode::Char('z'),
        KeyCode::Char('.'),
        KeyCode::Char('('),
        KeyCode::Char(' '),
        KeyCode::Enter,
        KeyCode::Backspace,
        KeyCode::Delete,
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Left,
        KeyCode::Right,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::PageUp,
        KeyCode::PageDown,
        KeyCode::Tab,
        KeyCode::Esc,
        KeyCode::F(1),
        KeyCode::F(2),
        KeyCode::F(8),
        KeyCode::F(12),
    ];
    let started = Instant::now();
    for i in 0..6000 {
        let code = codes[(next() % codes.len() as u64) as usize];
        let mods = match next() % 8 {
            0 => KeyModifiers::CONTROL,
            1 => KeyModifiers::ALT,
            2 => KeyModifiers::SHIFT,
            3 => KeyModifiers::CONTROL | KeyModifiers::SHIFT,
            _ => KeyModifiers::NONE,
        };
        app.handle_event(Event::Key(KeyEvent::new(code, mods)));
        if i % 500 == 499 {
            app.tick();
            render(&mut app, 80, 24);
            // Keep the fuzz in the editor/settings, not a quit dialog.
            app.palette = None;
        }
    }
    // Paste burst incl. one huge line, then render + tick.
    app.handle_event(Event::Paste("x".repeat(200_000)));
    app.tick();
    render(&mut app, 80, 24);
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "fuzz took {:?}",
        started.elapsed()
    );
    println!("fuzz 6000 keys + 200KB paste: {:?}", started.elapsed());
}

#[test]
fn perf_budgets() {
    if common::isolate("perf_budgets") {
        return;
    }
    let root = project("perf");
    // 10k-line file.
    let big: String = (0..10_000)
        .map(|i| format!("fn f{i}() {{ let value_{i} = {i}; }}\n"))
        .collect();
    std::fs::write(root.join("big.rs"), &big).unwrap();

    let t0 = Instant::now();
    let mut app = App::new(
        root.clone(),
        vec![root.join("big.rs")],
        "Visual Studio Dark",
        false,
    );
    render(&mut app, 160, 50);
    let startup = t0.elapsed();
    println!("startup+first frame: {startup:?}");
    assert!(startup < Duration::from_secs(10), "startup {startup:?}");

    // Frame render, steady state.
    let t0 = Instant::now();
    for _ in 0..50 {
        render(&mut app, 160, 50);
    }
    let frame = t0.elapsed() / 50;
    println!("frame render avg: {frame:?}");
    assert!(frame < Duration::from_millis(100), "frame {frame:?}");

    // Typing latency in the 10k-line file.
    let t0 = Instant::now();
    for _ in 0..200 {
        key(&mut app, KeyCode::Char('x'));
    }
    let typing = t0.elapsed() / 200;
    println!("typing per key: {typing:?}");
    assert!(typing < Duration::from_millis(50), "typing {typing:?}");

    // Idle tick cost (event loop housekeeping).
    let t0 = Instant::now();
    for _ in 0..100 {
        app.tick();
    }
    let idle = t0.elapsed() / 100;
    println!("idle tick avg: {idle:?}");
    assert!(idle < Duration::from_millis(20), "idle tick {idle:?}");

    // Diagnostics flood: 10k diagnostics render.
    let path = root.join("big.rs");
    app.lsp.diagnostics.insert(
        path,
        (0..10_000)
            .map(|i| termed::lsp::Diagnostic {
                line: i,
                col: 0,
                end_line: i,
                end_col: 5,
                severity: 1,
                message: "boom".into(),
                source: "perf".into(),
            })
            .collect(),
    );
    render(&mut app, 160, 50); // warm highlight caches after typing
    let t0 = Instant::now();
    render(&mut app, 160, 50);
    let flood = t0.elapsed();
    println!("10k diagnostics frame: {flood:?}");
    assert!(
        flood < Duration::from_secs(2),
        "diagnostics flood {flood:?}"
    );
    app.lsp.diagnostics.clear();

    // Screen open/close churn (leak smoke: time stays flat).
    let t0 = Instant::now();
    for _ in 0..100 {
        app.open_palette(PaletteMode::Settings);
        render(&mut app, 100, 30);
        app.palette = None;
    }
    let churn = t0.elapsed();
    println!("100x settings open/render/close: {churn:?}");
    assert!(churn < Duration::from_secs(20), "churn {churn:?}");
}

#[test]
fn index_chunking_minified_workspace_bounded() {
    // The 10 GiB class: minified single-line files must chunk bounded.
    let root = project("minified");
    for i in 0..20 {
        std::fs::write(root.join(format!("bundle{i}.js")), "x".repeat(500_000)).unwrap();
    }
    let t0 = Instant::now();
    let files = termed::embeddings::collect_workspace_files(&root, 2000, 512 * 1024);
    println!(
        "collected {} files, {} bytes in {:?}",
        files.len(),
        files.iter().map(|(_, t)| t.len()).sum::<usize>(),
        t0.elapsed()
    );
    assert!(t0.elapsed() < Duration::from_secs(30));
}

#[test]
fn polish_reopen_session_setup_models() {
    if common::isolate("polish_reopen_session_setup_models") {
        return;
    }
    let root = project("polish");
    std::fs::write(root.join("a.rs"), "fn a() {}\n").unwrap();
    std::fs::write(root.join("b.rs"), "fn b() {}\n").unwrap();
    let mut app = App::new(
        root.clone(),
        vec![root.join("a.rs"), root.join("b.rs")],
        "Visual Studio Dark",
        false,
    );
    assert_eq!(app.editors.len(), 2);
    app.run(Command::CloseTab);
    assert_eq!(app.editors.len(), 1);
    app.run(Command::ReopenClosedTab);
    assert_eq!(app.editors.len(), 2);
    // Session save/restore roundtrip.
    app.handle_event(Event::FocusLost);
    let mut app2 = App::new(root.clone(), vec![], "Visual Studio Dark", false);
    assert_eq!(app2.editors.len(), 2, "session restored");
    // Setup check + model manager render rows with descriptions.
    app2.run(Command::SetupCheck);
    let p = app2.palette.as_ref().unwrap();
    assert!(p.items.iter().any(|i| i.starts_with("Python:")));
    assert!(p.hints.iter().all(|h| !h.is_empty()));
    render(&mut app2, 100, 30);
    app2.run(Command::ModelManager);
    let p = app2.palette.as_ref().unwrap();
    assert!(!p.items.is_empty());
    render(&mut app2, 100, 30);
    // Command palette covers every registered command (keybind help
    // is generated from the same registry, so it cannot drift).
    app2.open_palette(PaletteMode::Commands);
    let p = app2.palette.as_ref().unwrap();
    assert!(p.items.len() >= termed::commands::COMMANDS.len());
    for cmd in termed::commands::COMMANDS {
        assert!(
            p.items.iter().any(|i| i == cmd.title),
            "command {} missing from palette",
            cmd.title
        );
    }
}
