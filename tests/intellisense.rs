//! Phase-2 IntelliSense tests: fake LSP server fixture over real stdio
//! JSON-RPC, Cargo.toml intelligence with fixture caches (no network),
//! and the in-app settings rows for the new config.

mod common;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::time::Duration;

use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use serde_json::json;
use termed::app::App;
use termed::cargo_intel::{self, CargoContext};
use termed::commands::Command;
use termed::config::IntellisenseConfig;
use termed::lsp::{self, LspClient, LspEvent};

fn temp_dir(tag: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "termed-intel-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// A minimal but real LSP server in Python: initialize, completion
/// (snippet + additionalTextEdits), hover, definition, rename,
/// signatureHelp, codeAction, formatting, documentSymbol, diagnostics
/// on didOpen, and a crash method.
const FAKE_SERVER: &str = r#"
import json, sys

def send(obj):
    body = json.dumps(obj).encode()
    sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
    sys.stdout.buffer.flush()

def read_msg():
    length = None
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        line = line.strip()
        if not line:
            break
        if line.lower().startswith(b"content-length:"):
            length = int(line.split(b":", 1)[1])
    if length is None:
        return None
    return json.loads(sys.stdin.buffer.read(length))

while True:
    msg = read_msg()
    if msg is None:
        break
    method = msg.get("method", "")
    mid = msg.get("id")
    params = msg.get("params") or {}
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": mid, "result": {"capabilities": {
            "textDocumentSync": {"openClose": True, "change": 2, "save": True},
            "completionProvider": {"triggerCharacters": ["."], "resolveProvider": True},
            "hoverProvider": True,
            "definitionProvider": True,
            "referencesProvider": True,
            "renameProvider": True,
            "signatureHelpProvider": {"triggerCharacters": ["(", ","]},
            "codeActionProvider": True,
            "documentFormattingProvider": True,
            "documentSymbolProvider": True,
            "positionEncoding": "utf-16",
        }}})
    elif method == "textDocument/didOpen":
        uri = params["textDocument"]["uri"]
        send({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {
            "uri": uri,
            "diagnostics": [{
                "range": {"start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 7}},
                "severity": 1, "source": "fake", "message": "undefined name",
            }],
        }})
    elif method == "textDocument/completion":
        send({"jsonrpc": "2.0", "id": mid, "result": {"isIncomplete": False, "items": [
            {"label": "println!", "kind": 15, "detail": "macro",
             "insertText": "println!(\"$1\")$0", "insertTextFormat": 2,
             "additionalTextEdits": [{
                 "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
                 "newText": "use std::io;\n"}]},
            {"label": "print", "kind": 3, "detail": "fn"},
        ]}})
    elif method == "completionItem/resolve":
        item = dict(params)
        item["documentation"] = {"kind": "markdown", "value": "Prints to stdout."}
        send({"jsonrpc": "2.0", "id": mid, "result": item})
    elif method == "textDocument/hover":
        send({"jsonrpc": "2.0", "id": mid, "result": {
            "contents": {"kind": "markdown", "value": "```rust\nfn main()\n```"}}})
    elif method == "textDocument/definition":
        uri = params["textDocument"]["uri"]
        send({"jsonrpc": "2.0", "id": mid, "result": [{
            "uri": uri,
            "range": {"start": {"line": 2, "character": 3}, "end": {"line": 2, "character": 7}}} ]})
    elif method == "textDocument/references":
        uri = params["textDocument"]["uri"]
        send({"jsonrpc": "2.0", "id": mid, "result": [
            {"uri": uri, "range": {"start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 7}}},
            {"uri": uri, "range": {"start": {"line": 4, "character": 1}, "end": {"line": 4, "character": 5}}},
        ]})
    elif method == "textDocument/rename":
        uri = params["textDocument"]["uri"]
        send({"jsonrpc": "2.0", "id": mid, "result": {"changes": {uri: [{
            "range": {"start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 7}},
            "newText": params.get("newName", "renamed")} ]}}})
    elif method == "textDocument/signatureHelp":
        send({"jsonrpc": "2.0", "id": mid, "result": {
            "signatures": [{"label": "fn add(a: i32, b: i32) -> i32",
                            "parameters": [{"label": "a: i32"}, {"label": "b: i32"}]}],
            "activeSignature": 0, "activeParameter": 1}})
    elif method == "textDocument/codeAction":
        send({"jsonrpc": "2.0", "id": mid, "result": [
            {"title": "Add missing import", "kind": "quickfix",
             "edit": {"changes": {}}} ]})
    elif method == "textDocument/formatting":
        send({"jsonrpc": "2.0", "id": mid, "result": [{
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
            "newText": "// formatted\n"}]})
    elif method == "textDocument/documentSymbol":
        send({"jsonrpc": "2.0", "id": mid, "result": [{
            "name": "main", "kind": 12,
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 2, "character": 1}},
            "selectionRange": {"start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 7}},
            "children": []}]})
    elif method == "fake/crash":
        sys.exit(3)
    elif method == "shutdown":
        send({"jsonrpc": "2.0", "id": mid, "result": None})
    elif method == "exit":
        break
    elif mid is not None:
        send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": "unknown"}})
"#;

fn spawn_fake(
    root: &std::path::Path,
) -> (
    std::sync::Arc<LspClient>,
    std::sync::mpsc::Receiver<LspEvent>,
) {
    let script = root.join("fake_lsp.py");
    std::fs::write(&script, FAKE_SERVER).unwrap();
    let python = if cfg!(windows) { "python" } else { "python3" };
    let (tx, rx) = channel();
    let client = LspClient::spawn(
        "rust",
        vec![python.into(), script.to_string_lossy().into_owned()],
        root.to_path_buf(),
        IntellisenseConfig::default(),
        tx,
    )
    .expect("spawn fake server");
    assert!(
        client.wait_ready(Duration::from_secs(10)),
        "initialize handshake"
    );
    (client, rx)
}

#[test]
fn fake_server_full_protocol_round_trip() {
    let root = temp_dir("fake");
    let file = root.join("main.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    let (client, rx) = spawn_fake(&root);
    assert_eq!(client.sync_kind(), 2, "incremental sync negotiated");
    assert!(client.supports("hoverProvider"));

    let uri = lsp::path_to_uri(&file);
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "rust", "version": 1, "text": "fn main() {}\n"}}),
    );
    // Diagnostics arrive as a notification event.
    let mut diagnostics = None;
    for _ in 0..50 {
        if let Ok(LspEvent::Notification { method, params, .. }) =
            rx.recv_timeout(Duration::from_millis(200))
            && method == "textDocument/publishDiagnostics"
        {
            diagnostics = Some(lsp::parse_diagnostics(&params).1);
            break;
        }
    }
    let diagnostics = diagnostics.expect("publishDiagnostics received");
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].severity, 1);
    assert_eq!(diagnostics[0].message, "undefined name");

    let pos = json!({"textDocument": {"uri": uri}, "position": {"line": 0, "character": 3}});
    let completion = client
        .request_blocking(
            "textDocument/completion",
            pos.clone(),
            Duration::from_secs(5),
        )
        .unwrap();
    let items = lsp::parse_completion_items(&completion, 100);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].label, "println!");
    assert!(items[0].snippet);
    assert_eq!(items[0].additional_edits.len(), 1);
    let (expanded, stops) = lsp::expand_snippet(&items[0].insert_text);
    assert_eq!(expanded, "println!(\"\")");
    assert_eq!(stops.len(), 2);

    let hover = client
        .request_blocking("textDocument/hover", pos.clone(), Duration::from_secs(5))
        .unwrap();
    assert!(
        hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("fn main")
    );

    let definition = client
        .request_blocking(
            "textDocument/definition",
            pos.clone(),
            Duration::from_secs(5),
        )
        .unwrap();
    let locations = lsp::parse_locations(&definition);
    assert_eq!(locations.len(), 1);
    assert_eq!(locations[0].line, 2);

    let mut rename_params = pos.clone();
    rename_params["newName"] = json!("start");
    let rename = client
        .request_blocking("textDocument/rename", rename_params, Duration::from_secs(5))
        .unwrap();
    let edits = lsp::parse_workspace_edit(&rename);
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].1[0].new_text, "start");

    let signature = client
        .request_blocking(
            "textDocument/signatureHelp",
            pos.clone(),
            Duration::from_secs(5),
        )
        .unwrap();
    assert_eq!(signature["activeParameter"], 1);

    let actions = client
        .request_blocking(
            "textDocument/codeAction",
            json!({"textDocument": {"uri": uri}, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "context": {"diagnostics": []}}),
            Duration::from_secs(5),
        )
        .unwrap();
    assert_eq!(actions[0]["title"], "Add missing import");

    let formatting = client
        .request_blocking(
            "textDocument/formatting",
            json!({"textDocument": {"uri": uri}, "options": {"tabSize": 4, "insertSpaces": true}}),
            Duration::from_secs(5),
        )
        .unwrap();
    assert_eq!(
        lsp::parse_text_edits(&formatting)[0].new_text,
        "// formatted\n"
    );

    // Crash: pending + event surface, client reports dead.
    client.notify("fake/crash", json!({}));
    let mut crashed = false;
    for _ in 0..50 {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(LspEvent::Crashed { .. }) => {
                crashed = true;
                break;
            }
            Ok(_) => {}
            Err(_) => {}
        }
    }
    assert!(crashed, "crash event delivered");
    assert!(!client.is_alive());
}

#[test]
fn malformed_and_oversize_frames_are_rejected() {
    let root = temp_dir("malformed");
    for (tag, body) in [
        (
            "garbage",
            "print('not json-rpc')\nimport time; time.sleep(5)\n",
        ),
        (
            "oversize",
            "import sys; sys.stdout.buffer.write(b'Content-Length: 999999999\\r\\n\\r\\n'); sys.stdout.buffer.flush()\nimport time; time.sleep(5)\n",
        ),
    ] {
        let script = root.join(format!("{tag}.py"));
        std::fs::write(&script, body).unwrap();
        let python = if cfg!(windows) { "python" } else { "python3" };
        let (tx, rx) = channel();
        let client = LspClient::spawn(
            "rust",
            vec![python.into(), script.to_string_lossy().into_owned()],
            root.clone(),
            IntellisenseConfig::default(),
            tx,
        )
        .unwrap();
        let mut crashed = false;
        for _ in 0..50 {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(LspEvent::Crashed { .. }) => {
                    crashed = true;
                    break;
                }
                Ok(_) => {}
                Err(_) => {}
            }
        }
        assert!(
            crashed,
            "{tag}: malformed/oversize must crash the client, not hang or OOM"
        );
        client.kill();
    }
}

#[test]
fn uri_and_position_conversions() {
    let path = PathBuf::from("/tmp/some dir/main.rs");
    let uri = lsp::path_to_uri(&path);
    assert_eq!(lsp::uri_to_path(&uri), Some(path));
    // utf-16: 'é' is 1 unit, '𝄞' is 2 units.
    assert_eq!(lsp::char_col_to_lsp("aé𝄞b", 3, "utf-16"), 4);
    assert_eq!(lsp::lsp_col_to_char("aé𝄞b", 4, "utf-16"), 3);
    assert_eq!(lsp::char_col_to_lsp("aé𝄞b", 2, "utf-8"), 3);
    assert_eq!(
        lsp::language_for_path(std::path::Path::new("x.cs")),
        Some("csharp")
    );
    assert_eq!(
        lsp::language_for_path(std::path::Path::new("Cargo.toml")),
        Some("toml")
    );
    assert_eq!(
        lsp::language_for_path(std::path::Path::new("x.unknown")),
        None
    );
}

#[test]
fn snippet_expansion_tabstops() {
    let (text, stops) = lsp::expand_snippet("fn ${1:name}($2) {\n\t$0\n}");
    assert_eq!(text, "fn name() {\n\t\n}");
    assert_eq!(stops.len(), 3);
    assert_eq!(&text[stops[0].0..stops[0].1], "name");
    let (text, _) = lsp::expand_snippet("${1|one,two|} $TM_FILENAME");
    assert_eq!(text, "one ");
}

const MANIFEST: &str = "\
[package]
name = \"demo\"
version = \"0.1.0\"

[dependencies]
serde = { version = \"1.0\", features = [\"derive\"] }
anyhow = \"1\"
tok

[dev-dependencies]
criterion = \"0.5\"
";

#[test]
fn cargo_context_and_declared_dependencies() {
    match cargo_intel::context_at(MANIFEST, 7, 3) {
        CargoContext::DependencyName { prefix } => assert_eq!(prefix, "tok"),
        other => panic!("expected dependency name, got {other:?}"),
    }
    match cargo_intel::context_at(MANIFEST, 5, 24) {
        CargoContext::Version { crate_name, .. } => assert_eq!(crate_name, "serde"),
        other => panic!("expected version, got {other:?}"),
    }
    let declared = cargo_intel::declared_dependencies(MANIFEST);
    assert_eq!(declared["serde"].0, "1.0");
    assert_eq!(declared["serde"].1, vec!["derive".to_string()]);
    assert_eq!(declared["anyhow"].0, "1");
    assert!(declared.contains_key("criterion"));
}

#[test]
fn cargo_index_fixture_cache_no_network() {
    let root = temp_dir("index");
    let lines = concat!(
        "{\"name\":\"serde\",\"vers\":\"1.0.200\",\"features\":{\"derive\":[],\"std\":[\"serde_derive\"]},\"yanked\":false}\n",
        "{\"name\":\"serde\",\"vers\":\"1.0.219\",\"features\":{\"derive\":[],\"std\":[],\"alloc\":[]},\"yanked\":false}\n",
        "{\"name\":\"serde\",\"vers\":\"1.0.220\",\"features\":{},\"yanked\":true}\n",
    );
    let info = cargo_intel::parse_index_lines(lines).unwrap();
    assert_eq!(info.versions[0], "1.0.219", "newest non-yanked first");
    assert!(info.features.contains(&"alloc".to_string()));

    // Fresh cache file is served without network.
    let cache_dir = root.join("cache");
    std::fs::create_dir_all(&cache_dir).unwrap();
    // Write through the same layout crate_info reads: ask it to populate
    // via a pre-seeded file discovered from a first offline miss is not
    // possible, so seed by mirroring the documented layout.
    let seeded = seed_index_cache(&cache_dir, "serde", lines);
    assert!(seeded);
    let info = cargo_intel::crate_info("serde", &cache_dir, Duration::from_secs(3600), false)
        .expect("cached crate info");
    assert_eq!(info.versions[0], "1.0.219");
    // Unknown crate, offline: None, no panic, no network.
    assert!(
        cargo_intel::crate_info(
            "definitely-not-a-crate-xyz",
            &cache_dir,
            Duration::ZERO,
            false
        )
        .is_none()
    );
}

fn seed_index_cache(cache_dir: &std::path::Path, name: &str, lines: &str) -> bool {
    // cargo_intel stores <cache_dir>/<name>.json (callers pass the
    // cargo-index directory); layout changes fail loudly above.
    std::fs::create_dir_all(cache_dir).unwrap();
    std::fs::write(cache_dir.join(format!("{name}.json")), lines).is_ok()
}

#[test]
fn cargo_diagnostics_flag_unknown_crate_and_feature() {
    let root = temp_dir("diag");
    let cargo_home = root.join("cargo-home");
    let cache_dir = root.join("cache");
    std::fs::create_dir_all(&cargo_home).unwrap();
    std::fs::create_dir_all(&cache_dir).unwrap();
    std::fs::write(
        root.join("Cargo.lock"),
        "[[package]]\nname = \"serde\"\nversion = \"1.0.219\"\n",
    )
    .unwrap();
    seed_index_cache(
        &cache_dir,
        "serde",
        "{\"name\":\"serde\",\"vers\":\"1.0.219\",\"features\":{\"derive\":[]},\"yanked\":false}\n",
    );
    let manifest = "\
[package]
name = \"demo\"
version = \"0.1.0\"

[dependencies]
serde = { version = \"1.0\", features = [\"derive\", \"bogus-feature\"] }
no-such-crate-xyz = \"9.9\"
";
    let diags = cargo_intel::cargo_diagnostics(manifest, &root, &cargo_home, &cache_dir);
    let messages: Vec<&str> = diags.iter().map(|(_, m)| m.as_str()).collect();
    assert!(
        messages.iter().any(|m| m.contains("bogus-feature")),
        "unknown feature flagged: {messages:?}"
    );
    assert!(
        messages.iter().any(|m| m.contains("no-such-crate-xyz")),
        "unknown crate flagged: {messages:?}"
    );
}

#[test]
fn intellisense_settings_rows_edit_and_persist() {
    if common::isolate("intellisense_settings_rows_edit_and_persist") {
        return;
    }
    let root = temp_dir("settings");
    let mut app = App::new(root.clone(), vec![], "Visual Studio Dark", false);
    app.run(Command::Settings);
    let choose = |app: &mut App, prefix: &str| {
        let p = app.palette.as_mut().expect("menu open");
        p.selected = p
            .filtered
            .iter()
            .position(|s| p.items[s.index].starts_with(prefix))
            .unwrap_or_else(|| panic!("{prefix}: {:?}", p.items));
        app.handle_event(Event::Key(KeyEvent::new(
            KeyCode::Enter,
            KeyModifiers::NONE,
        )));
    };
    assert!(app.preferences.intellisense.enabled);
    choose(&mut app, "IntelliSense (LSP):");
    assert!(!app.preferences.intellisense.enabled);
    choose(&mut app, "IntelliSense (LSP):");
    assert!(app.preferences.intellisense.enabled);
    choose(&mut app, "IntelliSense server commands:");
    app.handle_event(Event::Paste("rust=rust-analyzer; python=pylsp".into()));
    app.handle_event(Event::Key(KeyEvent::new(
        KeyCode::Enter,
        KeyModifiers::NONE,
    )));
    assert_eq!(
        app.preferences
            .intellisense
            .servers
            .get("python")
            .map(String::as_str),
        Some("pylsp")
    );
    choose(&mut app, "Rust: check command:");
    app.handle_event(Event::Paste("check".into()));
    app.handle_event(Event::Key(KeyEvent::new(
        KeyCode::Enter,
        KeyModifiers::NONE,
    )));
    assert_eq!(app.preferences.intellisense.rust_check, "check");
}

/// Live probe against a real rust-analyzer, when installed:
/// `cargo test --test intellisense live_rust_analyzer -- --ignored --nocapture`
#[test]
#[ignore = "requires rust-analyzer on PATH"]
fn live_rust_analyzer_probe() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let config = IntellisenseConfig::default();
    let command = lsp::resolve_server("rust", &config).expect("rust-analyzer on PATH");
    let (tx, _rx) = channel();
    let client = LspClient::spawn("rust", command, root.clone(), config, tx).unwrap();
    assert!(client.wait_ready(Duration::from_secs(60)), "initialize");
    let file = root.join("src/lib.rs");
    let text = std::fs::read_to_string(&file).unwrap();
    let uri = lsp::path_to_uri(&file);
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "rust", "version": 1, "text": text}}),
    );
    let pos = json!({"textDocument": {"uri": uri}, "position": {"line": 2, "character": 9}});
    // rust-analyzer answers null until the workspace is loaded; poll.
    let mut hover = serde_json::Value::Null;
    for _ in 0..60 {
        hover = client
            .request_blocking("textDocument/hover", pos.clone(), Duration::from_secs(60))
            .expect("hover responds");
        if !hover.is_null() {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    println!("hover: {hover}");
    assert!(!hover.is_null(), "hover eventually resolves");
    let completion = client
        .request_blocking("textDocument/completion", pos, Duration::from_secs(60))
        .expect("completion responds");
    let items = lsp::parse_completion_items(&completion, 100);
    println!("completion items at lib.rs:3:10 = {}", items.len());
    client.shutdown();
}
