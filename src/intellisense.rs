//! Editor-side IntelliSense: owns language-server clients, document
//! sync, completion/hover/signature popups, diagnostics, navigation,
//! rename/code-action/formatting application and Cargo.toml completion.
//! Every feature falls back to the built-in regex code intelligence
//! when no server is available for the language.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::KeyCode;
use serde_json::{Value, json};

use crate::app::{App, Focus, Palette, PaletteMode, ToastKind};
use crate::document::Selection;
use crate::lsp::{CompletionItem, Diagnostic, Location, LspClient, LspEvent, TextEdit};

#[derive(Clone, Debug)]
pub struct SemanticToken {
    pub line: usize,
    pub col: usize,
    pub len: usize,
    pub token_type: u32,
}

pub struct CompletionState {
    pub items: Vec<CompletionItem>,
    pub filtered: Vec<usize>,
    pub selected: usize,
    pub path: PathBuf,
    pub line: usize,
    /// Char column where the current word/prefix starts.
    pub prefix_start: usize,
    pub prefix: String,
}

pub struct HoverState {
    pub text: String,
    pub line: usize,
    pub col: usize,
}

#[derive(Clone)]
pub enum ListAction {
    Location(PathBuf, usize, usize),
    CodeAction(Value),
    ApplyWorkspaceEdit(Vec<(String, Vec<TextEdit>)>),
    None,
}

enum Pending {
    Completion {
        path: PathBuf,
        line: usize,
        prefix_start: usize,
        prefix: String,
        manual: bool,
    },
    Hover {
        line: usize,
        col: usize,
    },
    Signature,
    Definition {
        word: String,
    },
    References {
        word: String,
    },
    Rename,
    /// UE-349: prepareRename in flight; placeholder prefills prompt.
    PrepareRename {
        word: String,
    },
    CodeActions,
    Format {
        path: PathBuf,
        save_after: bool,
    },
    Symbols,
    WorkspaceSymbols,
    Inlay {
        path: PathBuf,
    },
    Semantic {
        path: PathBuf,
    },
    Folding {
        path: PathBuf,
    },
    ResolveCompletion {
        index: usize,
    },
}

struct OpenDoc {
    language: String,
    version: i64,
    text: String,
    dirty_since: Option<Instant>,
}

pub struct IntelliSense {
    clients: HashMap<String, Arc<LspClient>>,
    events_tx: Sender<LspEvent>,
    events_rx: Receiver<LspEvent>,
    pub diagnostics: HashMap<PathBuf, Vec<Diagnostic>>,
    pub inlay: HashMap<PathBuf, Vec<(usize, usize, String)>>,
    pub semantic: HashMap<PathBuf, Vec<SemanticToken>>,
    pub folding: HashMap<PathBuf, Vec<(usize, usize)>>,
    open_docs: HashMap<PathBuf, OpenDoc>,
    pub completion: Option<CompletionState>,
    pub hover: Option<HoverState>,
    pub signature: Option<String>,
    pending: HashMap<String, Pending>,
    tag_seq: u64,
    completion_request: Option<i64>,
    restarts: HashMap<String, (u32, Instant)>,
    unavailable: HashMap<String, Instant>,
    pub status: String,
    pub list_actions: Vec<ListAction>,
    snippet_stops: Vec<(usize, usize)>,
    completion_due: Option<Instant>,
    snippet_index: usize,
}

impl Default for IntelliSense {
    fn default() -> Self {
        let (events_tx, events_rx) = channel();
        Self {
            clients: HashMap::new(),
            events_tx,
            events_rx,
            diagnostics: HashMap::new(),
            inlay: HashMap::new(),
            semantic: HashMap::new(),
            folding: HashMap::new(),
            open_docs: HashMap::new(),
            completion: None,
            hover: None,
            signature: None,
            pending: HashMap::new(),
            tag_seq: 0,
            completion_request: None,
            restarts: HashMap::new(),
            unavailable: HashMap::new(),
            status: String::new(),
            list_actions: Vec::new(),
            snippet_stops: Vec::new(),
            completion_due: None,
            snippet_index: 0,
        }
    }
}

impl IntelliSense {
    fn next_tag(&mut self, kind: &str) -> String {
        self.tag_seq += 1;
        format!("{kind}-{}", self.tag_seq)
    }

    pub fn diagnostics_for(&self, path: &Path) -> &[Diagnostic] {
        self.diagnostics.get(path).map_or(&[], Vec::as_slice)
    }

    pub fn error_warning_counts(&self) -> (usize, usize) {
        let mut errors = 0;
        let mut warnings = 0;
        for diags in self.diagnostics.values() {
            for d in diags {
                match d.severity {
                    1 => errors += 1,
                    2 => warnings += 1,
                    _ => {}
                }
            }
        }
        (errors, warnings)
    }

    /// Live language-server clients (system readouts).
    pub fn client_count(&self) -> usize {
        self.clients.len()
    }

    /// Documents currently tracked for the servers.
    pub fn open_document_count(&self) -> usize {
        self.open_docs.len()
    }

    /// Requests sent and not yet answered.
    pub fn pending_request_count(&self) -> usize {
        self.pending.len()
    }

    /// Languages whose server failed to start recently.
    pub fn unavailable_count(&self) -> usize {
        self.unavailable.len()
    }

    /// Stop every language server and forget crash/backoff state; the
    /// next IntelliSense request relaunches on demand (UE-18). Returns
    /// how many clients were stopped.
    pub fn restart_all(&mut self) -> usize {
        let stopped = self.clients.len();
        self.clients.clear();
        self.open_docs.clear();
        self.restarts.clear();
        self.unavailable.clear();
        self.pending.clear();
        self.completion = None;
        self.hover = None;
        self.signature = None;
        self.status = "Language servers restarted".to_owned();
        stopped
    }
}

impl App {
    fn lsp_config(&self) -> crate::config::IntellisenseConfig {
        self.preferences.intellisense.clone()
    }

    /// Client for a language, spawning on first use. `None` = fallback.
    pub(crate) fn lsp_client(&mut self, language: &str, path: &Path) -> Option<Arc<LspClient>> {
        let config = self.lsp_config();
        if !config.enabled {
            return None;
        }
        if let Some(client) = self.lsp.clients.get(language) {
            if client.is_alive() {
                return Some(client.clone());
            }
            self.lsp.clients.remove(language);
        }
        if self
            .lsp
            .unavailable
            .get(language)
            .is_some_and(|at| at.elapsed() < Duration::from_secs(60))
        {
            return None;
        }
        // Crash-capped server: do not respawn from any other path
        // (new file open, completion, …) until the park expires.
        if self
            .lsp
            .restarts
            .get(language)
            .is_some_and(|(count, at)| *count >= 4 && *at > Instant::now())
        {
            return None;
        }
        let Some(command) = crate::lsp::resolve_server(language, &config) else {
            // Remember the miss: resolving scans PATH, and doing that on
            // every keystroke would drag typing to a halt.
            self.lsp
                .unavailable
                .insert(language.to_string(), Instant::now());
            self.lsp.status = format!("no {language} language server; built-in intelligence");
            return None;
        };
        let root = crate::lsp::find_root(path, language, &self.explorer.root);
        match LspClient::spawn(language, command, root, config, self.lsp.events_tx.clone()) {
            Ok(client) => {
                self.lsp.status = format!("{language} server starting…");
                self.lsp
                    .clients
                    .insert(language.to_string(), client.clone());
                Some(client)
            }
            Err(_) => {
                self.lsp
                    .unavailable
                    .insert(language.to_string(), Instant::now());
                self.lsp.status = format!("no {language} language server; built-in intelligence");
                None
            }
        }
    }

    fn lsp_client_for_active(&mut self) -> Option<(Arc<LspClient>, PathBuf, String)> {
        let path = self.editor()?.doc.path.clone()?;
        let language = crate::lsp::language_for_path(&path)?;
        let client = self.lsp_client(language, &path)?;
        Some((client, path, language.to_string()))
    }

    pub(crate) fn lsp_did_open(&mut self, path: &Path) {
        let Some(language) = crate::lsp::language_for_path(path) else {
            return;
        };
        let Some(client) = self.lsp_client(language, path) else {
            // Cargo.toml diagnostics still work without a server.
            self.cargo_diagnostics_refresh(path);
            return;
        };
        let Some(editor) = self
            .editors
            .iter()
            .find(|e| e.doc.path.as_deref() == Some(path))
        else {
            return;
        };
        let text = editor.doc.rope.to_string();
        if self.lsp.open_docs.contains_key(path) {
            return;
        }
        client.notify(
            "textDocument/didOpen",
            json!({"textDocument": {
                "uri": crate::lsp::path_to_uri(path),
                "languageId": language,
                "version": 1,
                "text": text
            }}),
        );
        self.lsp.open_docs.insert(
            path.to_path_buf(),
            OpenDoc {
                language: language.to_string(),
                version: 1,
                text,
                dirty_since: None,
            },
        );
        self.lsp_request_inlay_semantic(path);
    }

    pub(crate) fn lsp_did_close(&mut self, path: &Path) {
        if let Some(doc) = self.lsp.open_docs.remove(path)
            && let Some(client) = self.lsp.clients.get(&doc.language)
        {
            client.notify(
                "textDocument/didClose",
                json!({"textDocument": {"uri": crate::lsp::path_to_uri(path)}}),
            );
        }
        self.lsp.diagnostics.remove(path);
        self.lsp.inlay.remove(path);
        self.lsp.semantic.remove(path);
    }

    pub(crate) fn lsp_did_save(&mut self, path: &Path) {
        let Some(doc) = self.lsp.open_docs.get(path) else {
            return;
        };
        let language = doc.language.clone();
        self.lsp_flush_change(path, true);
        if let Some(client) = self.lsp.clients.get(&language) {
            client.notify(
                "textDocument/didSave",
                json!({"textDocument": {"uri": crate::lsp::path_to_uri(path)}}),
            );
        }
        self.cargo_diagnostics_refresh(path);
    }

    /// Send didChange for one document if its text changed (incremental
    /// single-range diff when the server supports it, else full text).
    pub(crate) fn lsp_flush_change(&mut self, path: &Path, force: bool) {
        let Some(editor) = self
            .editors
            .iter()
            .find(|e| e.doc.path.as_deref() == Some(path))
        else {
            return;
        };
        let text = editor.doc.rope.to_string();
        let Some(doc) = self.lsp.open_docs.get_mut(path) else {
            return;
        };
        if doc.text == text {
            doc.dirty_since = None;
            return;
        }
        if !force
            && doc
                .dirty_since
                .is_some_and(|at| at.elapsed() < Duration::from_millis(150))
        {
            return;
        }
        let language = doc.language.clone();
        let old = std::mem::replace(&mut doc.text, text.clone());
        doc.version += 1;
        let version = doc.version;
        doc.dirty_since = None;
        let Some(client) = self.lsp.clients.get(&language).cloned() else {
            return;
        };
        let changes = if client.sync_kind() == 2 {
            incremental_change(&old, &text, &client.encoding())
        } else {
            vec![json!({"text": text})]
        };
        client.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": crate::lsp::path_to_uri(path), "version": version},
                "contentChanges": changes
            }),
        );
        self.lsp_request_inlay_semantic(path);
    }

    fn lsp_request_inlay_semantic(&mut self, path: &Path) {
        let config = self.lsp_config();
        let Some(doc) = self.lsp.open_docs.get(path) else {
            return;
        };
        let language = doc.language.clone();
        let Some(client) = self.lsp.clients.get(&language).cloned() else {
            return;
        };
        if !client.is_ready() {
            return;
        }
        let uri = crate::lsp::path_to_uri(path);
        let lines = self
            .editors
            .iter()
            .find(|e| e.doc.path.as_deref() == Some(path))
            .map(|e| e.doc.len_lines())
            .unwrap_or(0);
        if config.inlay_hints && client.supports("inlayHintProvider") {
            let tag = self.lsp.next_tag("inlay");
            self.lsp.pending.insert(
                tag.clone(),
                Pending::Inlay {
                    path: path.to_path_buf(),
                },
            );
            client.request_async(
                &tag,
                "textDocument/inlayHint",
                json!({
                    "textDocument": {"uri": uri},
                    "range": {"start": {"line": 0, "character": 0},
                              "end": {"line": lines, "character": 0}}
                }),
            );
        }
        if client.supports_folding_range() {
            let tag = self.lsp.next_tag("folding");
            self.lsp.pending.insert(
                tag.clone(),
                Pending::Folding {
                    path: path.to_path_buf(),
                },
            );
            client.request_folding_ranges(&tag, &uri);
        }
        if config.semantic_tokens && client.supports("semanticTokensProvider") {
            let tag = self.lsp.next_tag("semantic");
            self.lsp.pending.insert(
                tag.clone(),
                Pending::Semantic {
                    path: path.to_path_buf(),
                },
            );
            client.request_async(
                &tag,
                "textDocument/semanticTokens/full",
                json!({"textDocument": {"uri": uri}}),
            );
        }
    }

    /// Poll server events, debounce document sync, restart crashed
    /// servers with backoff. Called from tick; returns true on change.
    pub(crate) fn lsp_poll(&mut self) -> bool {
        let mut changed = false;
        if self
            .lsp
            .completion_due
            .is_some_and(|due| Instant::now() >= due)
        {
            self.lsp.completion_due = None;
            self.lsp_completion(false);
            changed = true;
        }
        while let Ok(event) = self.lsp.events_rx.try_recv() {
            changed = true;
            match event {
                LspEvent::Ready { server } => {
                    self.lsp.status = format!("{server} IntelliSense ready");
                    self.lsp.restarts.remove(&server);
                    let paths: Vec<PathBuf> = self.lsp.open_docs.keys().cloned().collect();
                    for path in paths {
                        self.lsp_request_inlay_semantic(&path);
                    }
                }
                LspEvent::Crashed { server, reason } => {
                    self.lsp.clients.remove(&server);
                    let count = self
                        .lsp
                        .restarts
                        .get(&server)
                        .map(|(n, _)| n + 1)
                        .unwrap_or(1);
                    // Cap restarts: a server that keeps crashing (e.g. a
                    // broken pyright/pylsp install) must not respawn and
                    // re-announce forever. Announce the first crash and
                    // the final give-up only; stay silent in between.
                    const MAX_CRASHES: u32 = 4;
                    if count >= MAX_CRASHES {
                        self.lsp.restarts.insert(
                            server.clone(),
                            (count, Instant::now() + Duration::from_secs(3600)),
                        );
                        self.lsp.unavailable.insert(server.clone(), Instant::now());
                        self.lsp.status = format!(
                            "{server} server crashed ({reason}); giving up after {count} crashes, built-in fallback"
                        );
                    } else {
                        let backoff = Duration::from_secs((1u64 << count.min(5)).min(30));
                        self.lsp
                            .restarts
                            .insert(server.clone(), (count, Instant::now() + backoff));
                        if count == 1 {
                            self.lsp.status =
                                format!("{server} server crashed ({reason}); built-in fallback");
                        }
                    }
                    // Open docs must re-open on the restarted server.
                    self.lsp.open_docs.retain(|_, doc| doc.language != server);
                }
                LspEvent::Notification { method, params, .. } => {
                    self.lsp_notification(&method, &params);
                }
                LspEvent::Response { tag, result, .. } => {
                    if let Some(pending) = self.lsp.pending.remove(&tag) {
                        self.lsp_response(pending, result);
                    }
                }
            }
        }
        // Debounced didChange for edited open documents.
        let paths: Vec<PathBuf> = self.lsp.open_docs.keys().cloned().collect();
        for path in paths {
            let current = self
                .editors
                .iter()
                .find(|e| e.doc.path.as_deref() == Some(path.as_path()))
                .map(|e| e.doc.rope.to_string());
            if let Some(text) = current
                && let Some(doc) = self.lsp.open_docs.get_mut(&path)
                && doc.text != text
            {
                if doc.dirty_since.is_none() {
                    doc.dirty_since = Some(Instant::now());
                }
                self.lsp_flush_change(&path, false);
            }
        }
        // Restart crashed servers whose backoff expired and which still
        // have open editors.
        let due: Vec<String> = self
            .lsp
            .restarts
            .iter()
            .filter(|(_, (_, at))| Instant::now() >= *at)
            .map(|(lang, _)| lang.clone())
            .collect();
        for language in due {
            // Keep the crash count (removing it reset the count every
            // cycle, so backoff never grew and the cap never tripped);
            // park the entry until the next crash sets a real backoff,
            // or Ready clears it.
            if let Some(entry) = self.lsp.restarts.get_mut(&language) {
                entry.1 = Instant::now() + Duration::from_secs(3600);
            }
            let paths: Vec<PathBuf> = self
                .editors
                .iter()
                .filter_map(|e| e.doc.path.clone())
                .filter(|p| crate::lsp::language_for_path(p) == Some(language.as_str()))
                .collect();
            for path in paths {
                self.lsp_did_open(&path);
            }
        }
        changed
    }

    fn lsp_notification(&mut self, method: &str, params: &Value) {
        match method {
            "textDocument/publishDiagnostics" => {
                if !self.lsp_config().diagnostics {
                    return;
                }
                let (uri, diags) = crate::lsp::parse_diagnostics(params);
                if let Some(path) = crate::lsp::uri_to_path(&uri) {
                    let path = crate::search::absolute_path(&path);
                    if diags.is_empty() {
                        self.lsp.diagnostics.remove(&path);
                    } else {
                        self.lsp.diagnostics.insert(path, diags);
                    }
                }
            }
            "workspace/applyEdit" => {
                if let Some(edit) = params.get("edit") {
                    let edits = crate::lsp::parse_workspace_edit(edit);
                    self.lsp_preview_workspace_edit(edits, "Server edit");
                }
            }
            "window/showMessage" | "window/logMessage" => {
                if let Some(message) = params.get("message").and_then(Value::as_str) {
                    self.lsp.status = crate::lsp::cap_text(message);
                }
            }
            _ => {}
        }
    }

    fn cargo_diagnostics_refresh(&mut self, path: &Path) {
        if path.file_name().is_some_and(|n| n == "Cargo.toml")
            && self.lsp_config().cargo_completion
            && let Some(editor) = self
                .editors
                .iter()
                .find(|e| e.doc.path.as_deref() == Some(path))
        {
            let text = editor.doc.rope.to_string();
            let root = crate::lsp::find_root(path, "toml", &self.explorer.root);
            let cache = crate::config::config_dir().join("cargo-index");
            let found = crate::cargo_intel::cargo_diagnostics(
                &text,
                &root,
                &crate::cargo_intel::cargo_home(),
                &cache,
            );
            let diags: Vec<Diagnostic> = found
                .into_iter()
                .map(|(line, message)| Diagnostic {
                    line,
                    col: 0,
                    end_line: line,
                    end_col: 1,
                    severity: 2,
                    message,
                    source: "cargo".into(),
                })
                .collect();
            if diags.is_empty() {
                self.lsp.diagnostics.remove(path);
            } else {
                self.lsp.diagnostics.insert(path.to_path_buf(), diags);
            }
        }
    }
}

/// Single-range incremental change between two document versions.
fn incremental_change(old: &str, new: &str, encoding: &str) -> Vec<Value> {
    let old_chars: Vec<char> = old.chars().collect();
    let new_chars: Vec<char> = new.chars().collect();
    let mut prefix = 0;
    while prefix < old_chars.len()
        && prefix < new_chars.len()
        && old_chars[prefix] == new_chars[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_chars.len() - prefix
        && suffix < new_chars.len() - prefix
        && old_chars[old_chars.len() - 1 - suffix] == new_chars[new_chars.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let pos = |text: &str, char_idx: usize| -> (usize, usize) {
        let mut line = 0;
        let mut line_start = 0;
        for (i, ch) in text.chars().enumerate() {
            if i >= char_idx {
                break;
            }
            if ch == '\n' {
                line += 1;
                line_start = i + 1;
            }
        }
        let line_text: String = text.lines().nth(line).unwrap_or("").to_string();
        (
            line,
            crate::lsp::char_col_to_lsp(&line_text, char_idx - line_start, encoding),
        )
    };
    let (sl, sc) = pos(old, prefix);
    let (el, ec) = pos(old, old_chars.len() - suffix);
    let inserted: String = new_chars[prefix..new_chars.len() - suffix].iter().collect();
    vec![json!({
        "range": {
            "start": {"line": sl, "character": sc},
            "end": {"line": el, "character": ec}
        },
        "text": inserted
    })]
}

impl App {
    fn lsp_position_params(&self, path: &Path, client: &LspClient) -> Option<Value> {
        let editor = self.editor()?;
        let (line, col) = editor.cursor();
        let line_text = editor.doc.line_str(line);
        Some(json!({
            "textDocument": {"uri": crate::lsp::path_to_uri(path)},
            "position": {
                "line": line,
                "character": crate::lsp::char_col_to_lsp(&line_text, col, &client.encoding())
            }
        }))
    }

    fn word_prefix(&self) -> (usize, String) {
        let Some(editor) = self.editor() else {
            return (0, String::new());
        };
        let (line, col) = editor.cursor();
        let text = editor.doc.line_str(line);
        let chars: Vec<char> = text.chars().collect();
        let mut start = col.min(chars.len());
        while start > 0 && (chars[start - 1].is_alphanumeric() || chars[start - 1] == '_') {
            start -= 1;
        }
        (start, chars[start..col.min(chars.len())].iter().collect())
    }

    pub(crate) fn lsp_completion(&mut self, manual: bool) {
        let config = self.lsp_config();
        if !config.enabled {
            return;
        }
        // Cargo.toml built-in completion runs even without taplo.
        if self.cargo_completion() {
            return;
        }
        let Some((client, path, _)) = self.lsp_client_for_active() else {
            // No server is not "no completions": built-in intelligence
            // completes from the document, open editors, workspace
            // index, members, keywords, and snippets.
            if !self.builtin_completion() && manual {
                self.toast("No completions at this position", ToastKind::Info);
            }
            return;
        };
        self.lsp_did_open(&path);
        self.lsp_flush_change(&path, true);
        let Some(editor) = self.editor() else { return };
        let (line, _) = editor.cursor();
        let (prefix_start, prefix) = self.word_prefix();
        let mut params = match self.lsp_position_params(&path, &client) {
            Some(p) => p,
            None => return,
        };
        params["context"] = json!({
            "triggerKind": if manual { 1 } else { 2 },
        });
        if let Some(old) = self.lsp.completion_request.take() {
            client.cancel(old);
        }
        let tag = self.lsp.next_tag("completion");
        self.lsp.pending.insert(
            tag.clone(),
            Pending::Completion {
                path,
                line,
                prefix_start,
                prefix,
                manual,
            },
        );
        let id = client.request_async(&tag, "textDocument/completion", params);
        self.lsp.completion_request = Some(id);
    }

    /// Built-in Cargo.toml completion; true when it handled the request.
    fn cargo_completion(&mut self) -> bool {
        let config = self.lsp_config();
        if !config.cargo_completion {
            return false;
        }
        let Some(editor) = self.editor() else {
            return false;
        };
        let Some(path) = editor.doc.path.clone() else {
            return false;
        };
        if path.file_name().is_none_or(|n| n != "Cargo.toml") {
            return false;
        }
        let (line, col) = editor.cursor();
        let text = editor.doc.rope.to_string();
        let context = crate::cargo_intel::context_at(&text, line, col);
        let root = crate::lsp::find_root(&path, "toml", &self.explorer.root);
        let cache = crate::config::config_dir().join("cargo-index");
        let ttl = Duration::from_secs(config.cargo_index_ttl_hours * 3600);
        let (prefix_start, _) = self.word_prefix();
        let mut items: Vec<CompletionItem> = Vec::new();
        let mut push = |label: String, detail: String, insert: String| {
            items.push(CompletionItem {
                label: label.clone(),
                kind: 9,
                detail,
                insert_text: insert,
                filter_text: label,
                ..Default::default()
            });
        };
        match &context {
            crate::cargo_intel::CargoContext::DependencyName { prefix } => {
                let known =
                    crate::cargo_intel::known_crates(&root, &crate::cargo_intel::cargo_home());
                for (name, versions) in known
                    .iter()
                    .filter(|(name, _)| name.starts_with(prefix.as_str()))
                    .take(config.completion_max_items)
                {
                    let latest = versions.last().cloned().unwrap_or_default();
                    push(
                        name.clone(),
                        if latest.is_empty() {
                            "workspace member".into()
                        } else {
                            format!("crate · {latest} in lock/cache")
                        },
                        if latest.is_empty() {
                            format!("{name} = {{ path = \"\" }}")
                        } else {
                            format!("{name} = \"{latest}\"")
                        },
                    );
                }
            }
            crate::cargo_intel::CargoContext::Version { crate_name, prefix } => {
                let mut versions: Vec<String> =
                    crate::cargo_intel::known_crates(&root, &crate::cargo_intel::cargo_home())
                        .get(crate_name)
                        .cloned()
                        .unwrap_or_default();
                if let Some(info) = crate::cargo_intel::crate_info(crate_name, &cache, ttl, true) {
                    for v in info.versions {
                        if !versions.contains(&v) {
                            versions.push(v);
                        }
                    }
                }
                versions.sort_by_key(|v| std::cmp::Reverse(version_key(v)));
                for version in versions
                    .iter()
                    .filter(|v| v.starts_with(prefix.as_str()))
                    .take(config.completion_max_items)
                {
                    push(
                        version.clone(),
                        format!("{crate_name} version"),
                        version.clone(),
                    );
                }
            }
            crate::cargo_intel::CargoContext::Feature { crate_name, prefix } => {
                if let Some(info) = crate::cargo_intel::crate_info(crate_name, &cache, ttl, true) {
                    for feature in info
                        .features
                        .iter()
                        .filter(|f| f.starts_with(prefix.as_str()))
                        .take(config.completion_max_items)
                    {
                        push(
                            feature.clone(),
                            format!("{crate_name} feature"),
                            feature.clone(),
                        );
                    }
                }
            }
            _ => return false,
        }
        if items.is_empty() {
            return false;
        }
        let filtered: Vec<usize> = (0..items.len()).collect();
        self.lsp.completion = Some(CompletionState {
            items,
            filtered,
            selected: 0,
            path,
            line,
            prefix_start,
            prefix: String::new(),
        });
        true
    }

    pub(crate) fn lsp_hover(&mut self) {
        let config = self.lsp_config();
        if !config.enabled || !config.hover {
            return;
        }
        // Cargo dependency hover first.
        if self.cargo_hover() {
            return;
        }
        let Some((client, path, _)) = self.lsp_client_for_active() else {
            self.inspect_symbol_fallback();
            return;
        };
        self.lsp_did_open(&path);
        self.lsp_flush_change(&path, true);
        let Some(editor) = self.editor() else { return };
        let (line, col) = editor.cursor();
        let Some(params) = self.lsp_position_params(&path, &client) else {
            return;
        };
        let tag = self.lsp.next_tag("hover");
        self.lsp
            .pending
            .insert(tag.clone(), Pending::Hover { line, col });
        client.request_async(&tag, "textDocument/hover", params);
    }

    fn cargo_hover(&mut self) -> bool {
        let Some(editor) = self.editor() else {
            return false;
        };
        let Some(path) = editor.doc.path.clone() else {
            return false;
        };
        if path.file_name().is_none_or(|n| n != "Cargo.toml") {
            return false;
        }
        let (line, col) = editor.cursor();
        let text = editor.doc.rope.to_string();
        let name = match crate::cargo_intel::context_at(&text, line, col) {
            crate::cargo_intel::CargoContext::OnDependency { crate_name }
            | crate::cargo_intel::CargoContext::Version { crate_name, .. }
            | crate::cargo_intel::CargoContext::Feature { crate_name, .. } => crate_name,
            _ => return false,
        };
        let root = crate::lsp::find_root(&path, "toml", &self.explorer.root);
        let cache = crate::config::config_dir().join("cargo-index");
        let ttl = Duration::from_secs(self.lsp_config().cargo_index_ttl_hours * 3600);
        let declared = crate::cargo_intel::declared_dependencies(&text);
        let (version, features, _) = declared.get(&name).cloned().unwrap_or_default();
        let mut text_out = format!("crate {name}");
        if !version.is_empty() {
            text_out.push_str(&format!("\ndeclared: {version}"));
        }
        if !features.is_empty() {
            text_out.push_str(&format!("\nfeatures: {}", features.join(", ")));
        }
        if let Some(info) = crate::cargo_intel::crate_info(&name, &cache, ttl, true) {
            if let Some(latest) = info.versions.first() {
                text_out.push_str(&format!("\nlatest: {latest}"));
            }
            if !info.features.is_empty() {
                text_out.push_str(&format!(
                    "\navailable features: {}",
                    info.features.join(", ")
                ));
            }
        } else if let Some(versions) =
            crate::cargo_intel::known_crates(&root, &crate::cargo_intel::cargo_home()).get(&name)
            && let Some(latest) = versions.last()
        {
            text_out.push_str(&format!("\nin lock/cache: {latest}"));
        }
        self.lsp.hover = Some(HoverState {
            text: text_out,
            line,
            col,
        });
        true
    }

    pub(crate) fn lsp_signature_help(&mut self) {
        let config = self.lsp_config();
        if !config.enabled || !config.signature_help {
            return;
        }
        let Some((client, path, _)) = self.lsp_client_for_active() else {
            return;
        };
        self.lsp_did_open(&path);
        self.lsp_flush_change(&path, true);
        let Some(params) = self.lsp_position_params(&path, &client) else {
            return;
        };
        let tag = self.lsp.next_tag("signature");
        self.lsp.pending.insert(tag.clone(), Pending::Signature);
        client.request_async(&tag, "textDocument/signatureHelp", params);
    }

    /// LSP-first navigation; returns true when a request was sent.
    pub(crate) fn lsp_navigate(&mut self, method: &str, word: &str) -> bool {
        let Some((client, path, _)) = self.lsp_client_for_active() else {
            return false;
        };
        self.lsp_did_open(&path);
        self.lsp_flush_change(&path, true);
        let Some(params) = self.lsp_position_params(&path, &client) else {
            return false;
        };
        let tag = self.lsp.next_tag("nav");
        let pending = if method.ends_with("references") {
            Pending::References {
                word: word.to_string(),
            }
        } else {
            Pending::Definition {
                word: word.to_string(),
            }
        };
        self.lsp.pending.insert(tag.clone(), pending);
        let mut params = params;
        if method.ends_with("references") {
            params["context"] = json!({"includeDeclaration": true});
        }
        client.request_async(&tag, method, params);
        true
    }

    pub(crate) fn lsp_rename(&mut self, new_name: &str) -> bool {
        let Some((client, path, _)) = self.lsp_client_for_active() else {
            return false;
        };
        self.lsp_did_open(&path);
        self.lsp_flush_change(&path, true);
        let Some(mut params) = self.lsp_position_params(&path, &client) else {
            return false;
        };
        params["newName"] = json!(new_name);
        let tag = self.lsp.next_tag("rename");
        self.lsp.pending.insert(tag.clone(), Pending::Rename);
        client.request_async(&tag, "textDocument/rename", params);
        true
    }

    /// UE-349: ask the server to prepare a rename; the placeholder
    /// (when the server returns one) prefills the already-open prompt,
    /// and a null result reports the symbol as not renameable.
    pub(crate) fn lsp_prepare_rename(&mut self, word: &str) {
        let Some((client, path, _)) = self.lsp_client_for_active() else {
            return;
        };
        if !client.supports_prepare_rename() {
            return;
        }
        self.lsp_did_open(&path);
        self.lsp_flush_change(&path, true);
        let Some(params) = self.lsp_position_params(&path, &client) else {
            return;
        };
        let tag = self.lsp.next_tag("prepare-rename");
        self.lsp.pending.insert(
            tag.clone(),
            Pending::PrepareRename {
                word: word.to_string(),
            },
        );
        client.request_async(&tag, "textDocument/prepareRename", params);
    }

    pub(crate) fn lsp_code_actions(&mut self) {
        let Some((client, path, _)) = self.lsp_client_for_active() else {
            self.toast("No language server for code actions", ToastKind::Info);
            return;
        };
        self.lsp_did_open(&path);
        self.lsp_flush_change(&path, true);
        let Some(editor) = self.editor() else { return };
        let (line, col) = editor.cursor();
        let line_text = editor.doc.line_str(line);
        let character = crate::lsp::char_col_to_lsp(&line_text, col, &client.encoding());
        let diagnostics: Vec<Value> = self
            .lsp
            .diagnostics_for(&path)
            .iter()
            .filter(|d| d.line == line)
            .map(|d| {
                json!({
                    "range": {
                        "start": {"line": d.line, "character": d.col},
                        "end": {"line": d.end_line, "character": d.end_col}
                    },
                    "severity": d.severity,
                    "message": d.message,
                    "source": d.source
                })
            })
            .collect();
        let tag = self.lsp.next_tag("actions");
        self.lsp.pending.insert(tag.clone(), Pending::CodeActions);
        client.request_async(
            &tag,
            "textDocument/codeAction",
            json!({
                "textDocument": {"uri": crate::lsp::path_to_uri(&path)},
                "range": {
                    "start": {"line": line, "character": character},
                    "end": {"line": line, "character": character}
                },
                "context": {"diagnostics": diagnostics}
            }),
        );
    }

    pub(crate) fn lsp_format(&mut self, save_after: bool) -> bool {
        let Some((client, path, _)) = self.lsp_client_for_active() else {
            return false;
        };
        self.lsp_did_open(&path);
        self.lsp_flush_change(&path, true);
        let tag = self.lsp.next_tag("format");
        self.lsp.pending.insert(
            tag.clone(),
            Pending::Format {
                path: path.clone(),
                save_after,
            },
        );
        client.request_async(
            &tag,
            "textDocument/formatting",
            json!({
                "textDocument": {"uri": crate::lsp::path_to_uri(&path)},
                "options": {"tabSize": 4, "insertSpaces": true}
            }),
        );
        true
    }

    pub(crate) fn lsp_document_symbols(&mut self) {
        let Some((client, path, _)) = self.lsp_client_for_active() else {
            self.toast("No language server for symbols", ToastKind::Info);
            return;
        };
        self.lsp_did_open(&path);
        let tag = self.lsp.next_tag("symbols");
        self.lsp.pending.insert(tag.clone(), Pending::Symbols);
        client.request_async(
            &tag,
            "textDocument/documentSymbol",
            json!({"textDocument": {"uri": crate::lsp::path_to_uri(&path)}}),
        );
    }

    pub(crate) fn lsp_workspace_symbols(&mut self, query: &str) {
        let Some((client, _, _)) = self.lsp_client_for_active() else {
            self.toast("No language server for workspace symbols", ToastKind::Info);
            return;
        };
        let tag = self.lsp.next_tag("wsymbols");
        self.lsp
            .pending
            .insert(tag.clone(), Pending::WorkspaceSymbols);
        client.request_async(&tag, "workspace/symbol", json!({"query": query}));
    }

    pub(crate) fn lsp_problems(&mut self) {
        let mut items = Vec::new();
        let mut hints = Vec::new();
        let mut actions = Vec::new();
        let mut paths: Vec<PathBuf> = self.lsp.diagnostics.keys().cloned().collect();
        paths.sort();
        for path in paths {
            for diag in self.lsp.diagnostics_for(&path).to_vec() {
                let rel = crate::search::relative(&self.explorer.root, &path);
                let label = match diag.severity {
                    1 => "ERROR",
                    2 => "WARN",
                    3 => "INFO",
                    _ => "HINT",
                };
                items.push(format!(
                    "{label} {rel}:{}  {}",
                    diag.line + 1,
                    diag.message.lines().next().unwrap_or("")
                ));
                hints.push(diag.source.clone());
                actions.push(ListAction::Location(path.clone(), diag.line, diag.col));
            }
        }
        if items.is_empty() {
            self.toast("No problems reported", ToastKind::Success);
            return;
        }
        self.open_lsp_list(items, hints, actions);
    }

    pub(crate) fn lsp_next_diagnostic(&mut self, forward: bool) {
        let Some(editor) = self.editor() else { return };
        let Some(path) = editor.doc.path.clone() else {
            return;
        };
        let (line, _) = editor.cursor();
        let diags = self.lsp.diagnostics_for(&path);
        if diags.is_empty() {
            self.toast("No diagnostics in this file", ToastKind::Info);
            return;
        }
        let target = if forward {
            diags
                .iter()
                .find(|d| d.line > line)
                .or_else(|| diags.first())
        } else {
            diags
                .iter()
                .rev()
                .find(|d| d.line < line)
                .or_else(|| diags.last())
        };
        if let Some(diag) = target.cloned() {
            if let Some(e) = self.editor_mut() {
                let at = e.doc.idx(diag.line, diag.col);
                e.sel = Selection::caret(at);
                e.center_on_cursor();
                e.scroll_into_view();
            }
            self.toast(diag.message.clone(), ToastKind::Info);
            self.focus = Focus::Editor;
        }
    }

    fn open_lsp_list(&mut self, items: Vec<String>, hints: Vec<String>, actions: Vec<ListAction>) {
        let count = items.len();
        self.lsp.list_actions = actions;
        self.palette = Some(Palette {
            mode: PaletteMode::LspList,
            items,
            hints,
            filtered: (0..count)
                .map(|index| crate::fuzzy::Scored {
                    index,
                    score: 0,
                    positions: Vec::new(),
                })
                .collect(),
            ..Palette::default()
        });
        self.focus = Focus::Palette;
    }

    pub(crate) fn lsp_list_accept(&mut self, index: usize) {
        let Some(action) = self.lsp.list_actions.get(index).cloned() else {
            return;
        };
        self.palette = None;
        match action {
            ListAction::Location(path, line, col) => {
                self.open_file(&path);
                if let Some(e) = self.editor_mut() {
                    let at = e.doc.idx(line, col);
                    e.sel = Selection::caret(at);
                    e.center_on_cursor();
                    e.scroll_into_view();
                }
                self.focus = Focus::Editor;
            }
            ListAction::CodeAction(action) => {
                if let Some(edit) = action.get("edit") {
                    let edits = crate::lsp::parse_workspace_edit(edit);
                    self.lsp_preview_workspace_edit(edits, "Code action");
                } else if let Some(command) = action.get("command") {
                    self.lsp_execute_command(command.clone());
                } else if action.get("title").is_some() {
                    // Unresolved action: resolve then apply.
                    if let Some((client, _, _)) = self.lsp_client_for_active() {
                        let tag = self.lsp.next_tag("actions");
                        self.lsp.pending.insert(tag.clone(), Pending::CodeActions);
                        client.request_async(&tag, "codeAction/resolve", action);
                    }
                }
            }
            ListAction::ApplyWorkspaceEdit(edits) => {
                self.lsp_apply_workspace_edit(edits);
            }
            ListAction::None => {}
        }
    }

    fn lsp_execute_command(&mut self, command: Value) {
        let Some((client, _, _)) = self.lsp_client_for_active() else {
            return;
        };
        let tag = self.lsp.next_tag("command");
        self.lsp.pending.insert(tag.clone(), Pending::CodeActions);
        client.request_async(&tag, "workspace/executeCommand", command);
    }

    /// Preview a workspace edit as a list; first row applies it. Files
    /// are opened in editors so every change is undoable.
    fn lsp_preview_workspace_edit(&mut self, edits: Vec<(String, Vec<TextEdit>)>, title: &str) {
        let total: usize = edits.iter().map(|(_, e)| e.len()).sum();
        if total == 0 {
            self.toast("No edits returned", ToastKind::Info);
            return;
        }
        let mut items = vec![format!(
            "Apply {title}: {total} edit(s) in {} file(s)",
            edits.len()
        )];
        let mut hints = vec!["Opens each file; undo per file".to_string()];
        let mut actions = vec![ListAction::ApplyWorkspaceEdit(edits.clone())];
        for (uri, file_edits) in &edits {
            if let Some(path) = crate::lsp::uri_to_path(uri) {
                let rel = crate::search::relative(&self.explorer.root, &path);
                for edit in file_edits.iter().take(50) {
                    items.push(format!(
                        "{rel}:{}  {}",
                        edit.line + 1,
                        edit.new_text.lines().next().unwrap_or("")
                    ));
                    hints.push(String::new());
                    actions.push(ListAction::Location(path.clone(), edit.line, edit.col));
                }
            }
        }
        self.open_lsp_list(items, hints, actions);
    }

    fn lsp_apply_workspace_edit(&mut self, edits: Vec<(String, Vec<TextEdit>)>) {
        let mut applied = 0usize;
        for (uri, file_edits) in edits {
            let Some(path) = crate::lsp::uri_to_path(&uri) else {
                continue;
            };
            let path = crate::search::absolute_path(&path);
            self.open_file(&path);
            let encoding = self
                .lsp
                .open_docs
                .get(&path)
                .and_then(|doc| self.lsp.clients.get(&doc.language))
                .map(|c| c.encoding())
                .unwrap_or_else(|| "utf-16".into());
            if let Some(editor) = self
                .editors
                .iter_mut()
                .find(|e| e.doc.path.as_deref() == Some(path.as_path()))
            {
                applied += apply_text_edits(editor, &file_edits, &encoding);
            }
            self.lsp_flush_change(&path, true);
        }
        self.toast(
            format!("Applied {applied} edit(s); undo per file"),
            ToastKind::Success,
        );
        self.focus = Focus::Editor;
    }
}

/// Apply edits back-to-front so earlier offsets stay valid. Returns count.
pub fn apply_text_edits(
    editor: &mut crate::editor::Editor,
    edits: &[TextEdit],
    encoding: &str,
) -> usize {
    let mut sorted: Vec<TextEdit> = edits.to_vec();
    sorted.sort_by_key(|e| (std::cmp::Reverse(e.line), std::cmp::Reverse(e.col)));
    let mut applied = 0;
    for edit in sorted {
        let start_line = editor
            .doc
            .line_str(edit.line.min(editor.doc.len_lines().saturating_sub(1)));
        let end_line = editor
            .doc
            .line_str(edit.end_line.min(editor.doc.len_lines().saturating_sub(1)));
        let start_col = crate::lsp::lsp_col_to_char(&start_line, edit.col, encoding);
        let end_col = crate::lsp::lsp_col_to_char(&end_line, edit.end_col, encoding);
        let start = editor.doc.idx(edit.line, start_col);
        let end = editor.doc.idx(edit.end_line, end_col);
        if end >= start {
            editor.replace_range(start, end, &edit.new_text);
            applied += 1;
        }
    }
    applied
}

fn version_key(version: &str) -> Vec<u64> {
    version
        .split(['.', '-', '+'])
        .map(|part| part.parse::<u64>().unwrap_or(0))
        .collect()
}

impl App {
    fn lsp_response(&mut self, pending: Pending, result: Result<Value, String>) {
        match pending {
            Pending::Completion {
                path,
                line,
                prefix_start,
                prefix,
                manual,
            } => {
                let value = match result {
                    Ok(value) => value,
                    Err(err) => {
                        // Server error still completes from built-in
                        // intelligence; only report when even that is empty.
                        if !self.builtin_completion() && manual {
                            self.toast(format!("Completion failed: {err}"), ToastKind::Error);
                        }
                        return;
                    }
                };
                let max = self.lsp_config().completion_max_items;
                let mut items = crate::lsp::parse_completion_items(&value, max);
                if items.is_empty() {
                    // An empty server answer (still indexing, wrong
                    // position, member access it cannot resolve) falls
                    // back to built-in completion instead of a toast.
                    if !self.builtin_completion() {
                        self.lsp.completion = None;
                        if manual {
                            self.toast("No completions at this position", ToastKind::Info);
                        }
                    }
                    return;
                }
                // Merge built-in candidates the server did not return
                // (document symbols, members, snippets) after its own.
                let known: std::collections::HashSet<String> =
                    items.iter().map(|i| i.label.clone()).collect();
                for item in self.builtin_completion_items(max) {
                    if items.len() >= max {
                        break;
                    }
                    if !known.contains(&item.label) {
                        items.push(item);
                    }
                }
                let mut state = CompletionState {
                    items,
                    filtered: Vec::new(),
                    selected: 0,
                    path,
                    line,
                    prefix_start,
                    prefix,
                };
                refilter_completion(&mut state);
                self.lsp.completion = Some(state);
                self.lsp_resolve_selected();
            }
            Pending::ResolveCompletion { index } => {
                if let Ok(value) = result
                    && let Some(state) = &mut self.lsp.completion
                    && let Some(item) = state.items.get_mut(index)
                {
                    let resolved =
                        crate::lsp::parse_completion_items(&Value::Array(vec![value]), 1);
                    if let Some(resolved) = resolved.into_iter().next() {
                        if !resolved.documentation.is_empty() {
                            item.documentation = resolved.documentation;
                        }
                        if !resolved.detail.is_empty() {
                            item.detail = resolved.detail;
                        }
                        if !resolved.additional_edits.is_empty() {
                            item.additional_edits = resolved.additional_edits;
                        }
                    }
                }
            }
            Pending::Hover { line, col } => {
                let text = result.ok().and_then(|v| hover_text(&v));
                match text {
                    Some(text) if !text.trim().is_empty() => {
                        self.lsp.hover = Some(HoverState { text, line, col });
                    }
                    _ => self.inspect_symbol_fallback(),
                }
            }
            Pending::Signature => {
                self.lsp.signature = result.ok().and_then(|v| signature_text(&v));
            }
            Pending::Definition { word } => {
                let locations = result
                    .map(|v| crate::lsp::parse_locations(&v))
                    .unwrap_or_default();
                if locations.is_empty() {
                    self.goto_definition_fallback(&word);
                } else {
                    self.lsp_jump(&locations[0]);
                }
            }
            Pending::References { word } => {
                let locations = result
                    .map(|v| crate::lsp::parse_locations(&v))
                    .unwrap_or_default();
                if locations.is_empty() {
                    self.find_references_fallback(&word, false);
                } else {
                    self.lsp_show_locations(locations, &format!("References to {word}"));
                }
            }
            Pending::Rename => match result {
                Ok(value) => {
                    // UE-339: flat WorkspaceEdit parse — documentChanges
                    // supported, file ops counted and reported, never
                    // silently dropped.
                    let parsed = crate::lsp::parse_workspace_edit_flat(&value);
                    if parsed.skipped_file_ops > 0 {
                        self.toast(
                            format!(
                                "Rename: {} file operation(s) skipped ({})",
                                parsed.skipped_file_ops,
                                parsed.skipped_file_op_kinds.join(", ")
                            ),
                            ToastKind::Error,
                        );
                    }
                    if parsed.truncated {
                        self.toast(
                            "Rename edit list truncated — rename may be incomplete",
                            ToastKind::Error,
                        );
                    }
                    let edits = crate::lsp::group_lsp_text_edits(&parsed.edits);
                    self.lsp_preview_workspace_edit(edits, "Rename");
                }
                Err(e) => self.toast(format!("Rename failed: {e}"), ToastKind::Error),
            },
            Pending::PrepareRename { word } => {
                match result
                    .ok()
                    .and_then(|v| crate::lsp::parse_prepare_rename(&v))
                {
                    Some(prepared) => {
                        if let Some(placeholder) = prepared.placeholder
                            && !placeholder.is_empty()
                            && let Some(edit) = self.management.edit.as_mut()
                        {
                            edit.value = placeholder;
                        }
                    }
                    None => self.toast(
                        format!("`{word}` is not renameable here (prepareRename)"),
                        ToastKind::Error,
                    ),
                }
            }
            Pending::CodeActions => {
                let Ok(value) = result else { return };
                // A resolved single action or command result.
                if value.is_object() && value.get("edit").is_some() {
                    let edits = crate::lsp::parse_workspace_edit(&value["edit"]);
                    self.lsp_preview_workspace_edit(edits, "Code action");
                    return;
                }
                let Some(actions) = value.as_array() else {
                    return;
                };
                if actions.is_empty() {
                    self.toast("No code actions here", ToastKind::Info);
                    return;
                }
                let mut items = Vec::new();
                let mut hints = Vec::new();
                let mut list = Vec::new();
                for action in actions.iter().take(crate::lsp::MAX_ITEMS) {
                    let title = action
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("action");
                    let kind = action.get("kind").and_then(Value::as_str).unwrap_or("");
                    items.push(title.to_string());
                    hints.push(kind.to_string());
                    list.push(ListAction::CodeAction(action.clone()));
                }
                self.open_lsp_list(items, hints, list);
            }
            Pending::Format { path, save_after } => {
                if let Ok(value) = result {
                    let edits = crate::lsp::parse_text_edits(&value);
                    let encoding = self
                        .lsp
                        .open_docs
                        .get(&path)
                        .and_then(|doc| self.lsp.clients.get(&doc.language))
                        .map(|c| c.encoding())
                        .unwrap_or_else(|| "utf-16".into());
                    if let Some(editor) = self
                        .editors
                        .iter_mut()
                        .find(|e| e.doc.path.as_deref() == Some(path.as_path()))
                    {
                        apply_text_edits(editor, &edits, &encoding);
                    }
                    self.lsp_flush_change(&path, true);
                }
                if save_after {
                    self.save_active_now();
                }
            }
            Pending::Symbols => {
                let Ok(value) = result else { return };
                let Some(path) = self.editor().and_then(|e| e.doc.path.clone()) else {
                    return;
                };
                let mut rows = Vec::new();
                collect_symbols(&value, 0, &mut rows);
                if rows.is_empty() {
                    self.toast("No symbols in this file", ToastKind::Info);
                    return;
                }
                let (items, hints, actions): (Vec<_>, Vec<_>, Vec<_>) = rows
                    .into_iter()
                    .map(|(name, kind, line, col)| {
                        (name, kind, ListAction::Location(path.clone(), line, col))
                    })
                    .collect();
                self.open_lsp_list(items, hints, actions);
            }
            Pending::WorkspaceSymbols => {
                let Ok(value) = result else { return };
                let Some(symbols) = value.as_array() else {
                    return;
                };
                let mut items = Vec::new();
                let mut hints = Vec::new();
                let mut actions = Vec::new();
                for symbol in symbols.iter().take(crate::lsp::MAX_ITEMS) {
                    let name = symbol.get("name").and_then(Value::as_str).unwrap_or("");
                    let locations = symbol
                        .get("location")
                        .map(crate::lsp::parse_locations)
                        .unwrap_or_default();
                    if let Some(loc) = locations.first()
                        && let Some(path) = crate::lsp::uri_to_path(&loc.uri)
                    {
                        items.push(name.to_string());
                        hints.push(crate::search::relative(&self.explorer.root, &path).to_string());
                        actions.push(ListAction::Location(path, loc.line, loc.col));
                    }
                }
                if items.is_empty() {
                    self.toast("No workspace symbols matched", ToastKind::Info);
                } else {
                    self.open_lsp_list(items, hints, actions);
                }
            }
            Pending::Inlay { path } => {
                if let Ok(value) = result
                    && let Some(items) = value.as_array()
                {
                    let hints: Vec<(usize, usize, String)> = items
                        .iter()
                        .take(crate::lsp::MAX_ITEMS)
                        .filter_map(|item| {
                            let pos = item.get("position")?;
                            let label = match item.get("label") {
                                Some(Value::String(s)) => s.clone(),
                                Some(Value::Array(parts)) => parts
                                    .iter()
                                    .filter_map(|p| p.get("value").and_then(Value::as_str))
                                    .collect::<Vec<_>>()
                                    .join(""),
                                _ => return None,
                            };
                            Some((
                                pos.get("line")?.as_u64()? as usize,
                                pos.get("character")?.as_u64()? as usize,
                                crate::lsp::cap_text(&label),
                            ))
                        })
                        .collect();
                    self.lsp.inlay.insert(path, hints);
                }
            }
            Pending::Folding { path } => {
                if let Ok(value) = result {
                    let total = self
                        .editors
                        .iter()
                        .find(|e| e.doc.path.as_deref() == Some(path.as_path()))
                        .map(|e| e.doc.len_lines())
                        .unwrap_or(0);
                    let ranges =
                        crate::core::folding::parse_lsp_folding_ranges(&value, total);
                    self.lsp.folding.insert(path, ranges);
                }
            }
            Pending::Semantic { path } => {
                if let Ok(value) = result
                    && let Some(data) = value.get("data").and_then(Value::as_array)
                {
                    let mut tokens = Vec::new();
                    let (mut line, mut col) = (0usize, 0usize);
                    for chunk in data.chunks(5).take(crate::lsp::MAX_ITEMS * 4) {
                        if chunk.len() < 5 {
                            break;
                        }
                        let get = |i: usize| chunk[i].as_u64().unwrap_or(0) as usize;
                        let (dl, dc, len, ty) = (get(0), get(1), get(2), get(3));
                        if dl == 0 {
                            col += dc;
                        } else {
                            line += dl;
                            col = dc;
                        }
                        tokens.push(SemanticToken {
                            line,
                            col,
                            len,
                            token_type: ty as u32,
                        });
                    }
                    self.lsp.semantic.insert(path, tokens);
                }
            }
        }
    }

    fn lsp_resolve_selected(&mut self) {
        let Some(state) = &self.lsp.completion else {
            return;
        };
        let Some(&index) = state.filtered.get(state.selected) else {
            return;
        };
        let Some(item) = state.items.get(index) else {
            return;
        };
        if !item.documentation.is_empty() || item.raw.is_null() {
            return;
        }
        let raw = item.raw.clone();
        let Some((client, _, _)) = self.lsp_client_for_active() else {
            return;
        };
        let tag = self.lsp.next_tag("resolve");
        self.lsp
            .pending
            .insert(tag.clone(), Pending::ResolveCompletion { index });
        client.request_async(&tag, "completionItem/resolve", raw);
    }

    fn lsp_jump(&mut self, location: &Location) {
        let Some(path) = crate::lsp::uri_to_path(&location.uri) else {
            return;
        };
        let path = crate::search::absolute_path(&path);
        self.open_file(&path);
        // Convert LSP column using the target line.
        let col = self
            .editor()
            .map(|e| {
                let line_text = e.doc.line_str(location.line);
                crate::lsp::lsp_col_to_char(&line_text, location.col, "utf-16")
            })
            .unwrap_or(location.col);
        if let Some(e) = self.editor_mut() {
            let at = e.doc.idx(location.line, col);
            e.sel = Selection::caret(at);
            e.center_on_cursor();
            e.scroll_into_view();
        }
        self.focus = Focus::Editor;
    }

    fn lsp_show_locations(&mut self, locations: Vec<Location>, _title: &str) {
        let mut items = Vec::new();
        let mut hints = Vec::new();
        let mut actions = Vec::new();
        for loc in &locations {
            if let Some(path) = crate::lsp::uri_to_path(&loc.uri) {
                let rel = crate::search::relative(&self.explorer.root, &path);
                items.push(format!("{rel}:{}", loc.line + 1));
                hints.push(String::new());
                actions.push(ListAction::Location(path, loc.line, loc.col));
            }
        }
        if items.len() == 1 {
            self.lsp_jump(&locations[0]);
        } else {
            self.open_lsp_list(items, hints, actions);
        }
    }

    /// Completion popup key handling; true when consumed.
    pub(crate) fn lsp_completion_key(&mut self, code: KeyCode) -> bool {
        if self.lsp.completion.is_none() {
            // Snippet tabstop navigation.
            if code == KeyCode::Tab && !self.lsp.snippet_stops.is_empty() {
                self.snippet_next();
                return true;
            }
            if code == KeyCode::Esc {
                self.lsp.hover = None;
                self.lsp.signature = None;
            }
            return false;
        }
        match code {
            KeyCode::Down => {
                if let Some(state) = &mut self.lsp.completion
                    && !state.filtered.is_empty()
                {
                    state.selected = (state.selected + 1) % state.filtered.len();
                }
                self.lsp_resolve_selected();
                true
            }
            KeyCode::Up => {
                if let Some(state) = &mut self.lsp.completion
                    && !state.filtered.is_empty()
                {
                    state.selected =
                        (state.selected + state.filtered.len() - 1) % state.filtered.len();
                }
                self.lsp_resolve_selected();
                true
            }
            KeyCode::Enter | KeyCode::Tab => {
                self.lsp_completion_accept();
                true
            }
            KeyCode::Esc => {
                self.lsp.completion = None;
                true
            }
            KeyCode::Char(c) if c.is_alphanumeric() || c == '_' => {
                // Let the editor insert, then refilter in the trigger hook.
                false
            }
            KeyCode::Backspace => false,
            _ => {
                self.lsp.completion = None;
                false
            }
        }
    }

    /// After a character was typed in the editor: trigger/refilter
    /// completion and signature help.
    pub(crate) fn lsp_after_type(&mut self, typed: Option<char>) {
        let config = self.lsp_config();
        if !config.enabled {
            return;
        }
        // Mark document dirty for debounced sync.
        if let Some(path) = self.editor().and_then(|e| e.doc.path.clone())
            && let Some(doc) = self.lsp.open_docs.get_mut(&path)
            && doc.dirty_since.is_none()
        {
            doc.dirty_since = Some(Instant::now());
        }
        if self.lsp.completion.is_some() {
            let (_, prefix) = self.word_prefix();
            if let Some(state) = &mut self.lsp.completion {
                state.prefix = prefix;
                refilter_completion(state);
                if state.filtered.is_empty() {
                    self.lsp.completion = None;
                }
            }
            return;
        }
        if let Some(c) = typed {
            if config.signature_help && (c == '(' || c == ',') {
                self.lsp_signature_help();
            }
            if c == ')' {
                self.lsp.signature = None;
            }
            if config.completion_auto_trigger
                && (config.completion_trigger_chars.contains(c)
                    || (c.is_alphanumeric() && self.word_prefix().1.len() >= 2))
            {
                // Debounce: coalesce a burst of keystrokes into one
                // request, fired from lsp_poll.
                self.lsp.completion_due = Some(Instant::now() + Duration::from_millis(60));
            }
        }
    }

    fn lsp_completion_accept(&mut self) {
        let Some(state) = self.lsp.completion.take() else {
            return;
        };
        let Some(&index) = state.filtered.get(state.selected) else {
            return;
        };
        let Some(item) = state.items.get(index).cloned() else {
            return;
        };
        let snippets = self.lsp_config().completion_snippets;
        let Some(editor) = self.editor_mut() else {
            return;
        };
        let (line, col) = editor.cursor();
        let start = editor.doc.idx(line, state.prefix_start);
        let end = editor.doc.idx(line, col);
        let (insert, stops) = if item.snippet && snippets {
            crate::lsp::expand_snippet(&item.insert_text)
        } else {
            (item.insert_text.clone(), Vec::new())
        };
        // Server textEdit range wins over the word prefix when present.
        let (start, end) = if let Some(edit) = &item.edit {
            let line_text = editor.doc.line_str(edit.line);
            let sc = crate::lsp::lsp_col_to_char(&line_text, edit.col, "utf-16");
            let ec = crate::lsp::lsp_col_to_char(&line_text, edit.end_col, "utf-16");
            (
                editor.doc.idx(edit.line, sc),
                editor.doc.idx(edit.end_line, ec),
            )
        } else {
            (start, end)
        };
        editor.replace_range(start, end, &insert);
        let caret = start + insert.chars().count();
        editor.sel = Selection::caret(caret);
        editor.scroll_into_view();
        // Auto-import and friends.
        if !item.additional_edits.is_empty()
            && let Some(editor) = self.editor_mut()
        {
            apply_text_edits(editor, &item.additional_edits, "utf-16");
        }
        if !stops.is_empty() {
            self.lsp.snippet_stops = stops
                .into_iter()
                .map(|(s, e)| (start + s, start + e))
                .collect();
            self.lsp.snippet_index = 0;
            self.snippet_select_current();
        }
        if let Some(path) = self.editor().and_then(|e| e.doc.path.clone()) {
            self.lsp_flush_change(&path, true);
        }
    }

    fn snippet_select_current(&mut self) {
        if let Some(&(start, end)) = self.lsp.snippet_stops.get(self.lsp.snippet_index)
            && let Some(editor) = self.editor_mut()
        {
            editor.sel = Selection::new(start, end);
            editor.scroll_into_view();
        }
    }

    fn snippet_next(&mut self) {
        self.lsp.snippet_index += 1;
        if self.lsp.snippet_index >= self.lsp.snippet_stops.len() {
            self.lsp.snippet_stops.clear();
            self.lsp.snippet_index = 0;
        } else {
            self.snippet_select_current();
        }
    }
}

fn refilter_completion(state: &mut CompletionState) {
    // Fuzzy, ranked: exact/prefix/camel/subsequence against filter text
    // and label, best first. Server order breaks ties, so its own
    // ranking survives inside a quality tier.
    let mut scored: Vec<(i64, usize)> = state
        .items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            let score = prefix_score(&item.filter_text, &state.prefix)
                .into_iter()
                .chain(prefix_score(&item.label, &state.prefix))
                .max()?;
            Some((score, i))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    state.filtered = scored.into_iter().map(|(_, i)| i).collect();
    state.selected = state.selected.min(state.filtered.len().saturating_sub(1));
}

fn hover_text(value: &Value) -> Option<String> {
    match value.get("contents") {
        Some(Value::String(s)) => Some(crate::lsp::cap_text(s)),
        Some(Value::Object(obj)) => obj
            .get("value")
            .and_then(Value::as_str)
            .map(crate::lsp::cap_text),
        Some(Value::Array(parts)) => Some(
            parts
                .iter()
                .filter_map(|p| match p {
                    Value::String(s) => Some(s.clone()),
                    Value::Object(o) => o.get("value").and_then(Value::as_str).map(String::from),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        _ => None,
    }
}

fn signature_text(value: &Value) -> Option<String> {
    let signatures = value.get("signatures")?.as_array()?;
    let active = value
        .get("activeSignature")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let signature = signatures.get(active).or_else(|| signatures.first())?;
    let label = signature.get("label").and_then(Value::as_str)?;
    let active_param = value
        .get("activeParameter")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let param = signature
        .get("parameters")
        .and_then(Value::as_array)
        .and_then(|params| params.get(active_param))
        .and_then(|p| p.get("label"))
        .and_then(|l| match l {
            Value::String(s) => Some(s.clone()),
            Value::Array(range) => {
                let start = range.first()?.as_u64()? as usize;
                let end = range.get(1)?.as_u64()? as usize;
                Some(label.chars().skip(start).take(end - start).collect())
            }
            _ => None,
        });
    Some(match param {
        Some(param) => format!("{label}  ·  {param}"),
        None => label.to_string(),
    })
}

fn collect_symbols(value: &Value, depth: usize, out: &mut Vec<(String, String, usize, usize)>) {
    let Some(items) = value.as_array() else {
        return;
    };
    for item in items.iter().take(crate::lsp::MAX_ITEMS) {
        let name = item.get("name").and_then(Value::as_str).unwrap_or("");
        let kind = item.get("kind").and_then(Value::as_u64).unwrap_or(0);
        // DocumentSymbol (range/selectionRange) or SymbolInformation (location).
        let range = item
            .get("selectionRange")
            .or_else(|| item.get("range"))
            .or_else(|| item.get("location").and_then(|l| l.get("range")));
        let (line, col) = range
            .and_then(|r| r.get("start"))
            .map(|p| {
                (
                    p.get("line").and_then(Value::as_u64).unwrap_or(0) as usize,
                    p.get("character").and_then(Value::as_u64).unwrap_or(0) as usize,
                )
            })
            .unwrap_or((0, 0));
        out.push((
            format!("{}{}", "  ".repeat(depth), name),
            crate::lsp::completion_kind_label(kind).to_string(),
            line,
            col,
        ));
        if let Some(children) = item.get("children") {
            collect_symbols(children, depth + 1, out);
        }
    }
}

impl App {
    /// Agent-tool navigation: blocking request with a short timeout on an
    /// already-running (or freshly spawned) server. `None` = no server,
    /// caller falls back to built-in code intelligence.
    pub fn lsp_agent_navigate(
        &mut self,
        path: &Path,
        line: usize,
        col: usize,
        method: &str,
    ) -> Option<Vec<crate::lsp::Location>> {
        let language = crate::lsp::language_for_path(path)?;
        self.lsp_did_open(path);
        let client = self.lsp_client(language, path)?;
        if !client.wait_ready(Duration::from_secs(5)) {
            return None;
        }
        self.lsp_flush_change(path, true);
        let line_text = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| text.lines().nth(line).map(str::to_string))
            .unwrap_or_default();
        let params = json!({
            "textDocument": { "uri": crate::lsp::path_to_uri(path) },
            "position": {
                "line": line,
                "character": crate::lsp::char_col_to_lsp(&line_text, col, &client.encoding()),
            },
            "context": { "includeDeclaration": true },
        });
        let result = client
            .request_blocking(method, params, Duration::from_secs(5))
            .ok()?;
        Some(crate::lsp::parse_locations(&result))
    }
}

// ============================================================ built-in completion
//
// The language server is an enhancement, never a prerequisite. When no
// server exists for the file, when it is still indexing, or when it
// answers with an empty list, completion still works from what the
// editor already knows: definitions and identifiers in this document,
// symbols in other open editors, the workspace symbol index when built,
// member names harvested after `.`/`::`/`->`, and the language's
// keywords and snippets. Server items are merged with these, never
// replaced by an empty toast.

/// One scored built-in candidate before it becomes a CompletionItem.
struct BuiltinCandidate {
    label: String,
    kind: u64,
    detail: String,
    insert_text: String,
    snippet: bool,
    score: i64,
}

fn completion_language(path: Option<&Path>) -> &'static str {
    if let Some(path) = path {
        if let Some(language) = crate::lsp::language_for_path(path) {
            return language;
        }
        return match path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "md" | "markdown" => "markdown",
            "sh" | "bash" | "zsh" => "shell",
            "ps1" => "powershell",
            "html" | "htm" => "html",
            "css" | "scss" => "css",
            "sql" => "sql",
            "java" => "java",
            "php" => "php",
            "rb" => "ruby",
            "lua" => "lua",
            "swift" => "swift",
            "kt" | "kts" => "kotlin",
            _ => "text",
        };
    }
    "text"
}

/// Prefix match quality: exact > case-sensitive prefix > insensitive
/// prefix > camel-case initials > subsequence. `None` = no match.
/// An empty prefix matches everything at base quality (member lists
/// right after `.` start empty).
fn prefix_score(label: &str, prefix: &str) -> Option<i64> {
    if prefix.is_empty() {
        return Some(100);
    }
    if label == prefix {
        return Some(1_000);
    }
    if label.starts_with(prefix) {
        return Some(900 - (label.len() - prefix.len()) as i64);
    }
    let label_l = label.to_ascii_lowercase();
    let prefix_l = prefix.to_ascii_lowercase();
    if label_l.starts_with(&prefix_l) {
        return Some(800 - (label.len() - prefix.len()) as i64);
    }
    // Camel initials: "fb" matches "foo_bar" and "FooBar".
    let initials: String = label
        .chars()
        .enumerate()
        .filter(|(i, c)| {
            *i == 0 || c.is_ascii_uppercase() || label.chars().nth(i - 1).is_some_and(|p| p == '_')
        })
        .map(|(_, c)| c.to_ascii_lowercase())
        .collect();
    if initials.starts_with(&prefix_l) {
        return Some(600);
    }
    // Subsequence.
    let mut rest = label_l.chars();
    for want in prefix_l.chars() {
        if !rest.any(|c| c == want) {
            return None;
        }
    }
    Some(400 - label.len() as i64)
}

/// Identifiers in `text` with use counts and nearest line distance to
/// the caret. Bounded scan so completion stays instant on huge files.
fn harvest_identifiers(text: &str, caret_line: usize) -> HashMap<String, (usize, usize)> {
    let mut out: HashMap<String, (usize, usize)> = HashMap::new();
    for (line_no, line) in text.lines().enumerate().take(20_000) {
        let mut current = String::new();
        let flush = |current: &mut String, out: &mut HashMap<String, (usize, usize)>| {
            if current.len() >= 2 && !current.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                let entry = out
                    .entry(std::mem::take(current))
                    .or_insert((0, usize::MAX));
                entry.0 += 1;
                entry.1 = entry.1.min(line_no.abs_diff(caret_line));
            } else {
                current.clear();
            }
        };
        for c in line.chars() {
            if c.is_alphanumeric() || c == '_' {
                current.push(c);
            } else {
                flush(&mut current, &mut out);
            }
        }
        flush(&mut current, &mut out);
        if out.len() > 8_000 {
            break;
        }
    }
    out
}

/// Member names used after `.`, `::`, or `->` anywhere in `text`, with
/// use counts. This is what makes `value.` complete even with no server.
fn harvest_members(text: &str) -> HashMap<String, usize> {
    let mut out: HashMap<String, usize> = HashMap::new();
    let chars: Vec<char> = text.chars().take(2_000_000).collect();
    let mut i = 0;
    while i < chars.len() {
        let member_start = if chars[i] == '.'
            && chars
                .get(i + 1)
                .is_some_and(|c| c.is_alphabetic() || *c == '_')
        {
            Some(i + 1)
        } else if chars[i] == ':'
            && chars.get(i + 1) == Some(&':')
            && chars
                .get(i + 2)
                .is_some_and(|c| c.is_alphabetic() || *c == '_')
        {
            Some(i + 2)
        } else if chars[i] == '-'
            && chars.get(i + 1) == Some(&'>')
            && chars
                .get(i + 2)
                .is_some_and(|c| c.is_alphabetic() || *c == '_')
        {
            Some(i + 2)
        } else {
            None
        };
        if let Some(start) = member_start {
            let mut end = start;
            while end < chars.len() && (chars[end].is_alphanumeric() || chars[end] == '_') {
                end += 1;
            }
            if end - start >= 2 {
                *out.entry(chars[start..end].iter().collect()).or_insert(0) += 1;
            }
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

fn symbol_kind_number(kind: crate::code_intel::SymbolKind) -> u64 {
    use crate::code_intel::SymbolKind;
    match kind {
        SymbolKind::Function => 3,
        SymbolKind::Type => 7,
        SymbolKind::Constant => 21,
        SymbolKind::Macro => 15,
        _ => 6,
    }
}

/// Keywords and snippets per language: (keywords, [(label, detail, insert)]).
fn language_vocabulary(
    language: &str,
) -> (
    &'static [&'static str],
    &'static [(&'static str, &'static str, &'static str)],
) {
    match language {
        "rust" => (
            &[
                "fn", "let", "mut", "pub", "struct", "enum", "impl", "trait", "match", "if",
                "else", "for", "while", "loop", "return", "break", "continue", "use", "mod",
                "const", "static", "ref", "move", "async", "await", "dyn", "where", "type",
                "unsafe", "crate", "self", "Self", "super", "in", "as", "true", "false",
            ],
            &[
                ("fn", "function", "fn ${1:name}(${2}) {\n    $0\n}"),
                ("pfn", "pub fn", "pub fn ${1:name}(${2}) {\n    $0\n}"),
                ("impl", "impl block", "impl ${1:Type} {\n    $0\n}"),
                (
                    "match",
                    "match expression",
                    "match ${1:value} {\n    ${2:pattern} => $0,\n    _ => {}\n}",
                ),
                ("for", "for loop", "for ${1:item} in ${2:iter} {\n    $0\n}"),
                (
                    "iflet",
                    "if let",
                    "if let Some(${1:value}) = ${2:option} {\n    $0\n}",
                ),
                ("test", "unit test", "#[test]\nfn ${1:name}() {\n    $0\n}"),
                ("derive", "derive attribute", "#[derive(${1:Debug, Clone})]"),
                ("println", "println!", "println!(\"$0\");"),
                ("todo", "todo!", "todo!(\"$0\")"),
            ],
        ),
        "python" => (
            &[
                "def", "class", "return", "if", "elif", "else", "for", "while", "import", "from",
                "as", "with", "try", "except", "finally", "raise", "lambda", "yield", "async",
                "await", "pass", "break", "continue", "and", "or", "not", "in", "is", "None",
                "True", "False", "global", "nonlocal", "assert", "del",
            ],
            &[
                ("def", "function", "def ${1:name}(${2}):\n    $0"),
                (
                    "class",
                    "class",
                    "class ${1:Name}:\n    def __init__(self${2}):\n        $0",
                ),
                ("for", "for loop", "for ${1:item} in ${2:iterable}:\n    $0"),
                ("with", "with block", "with ${1:expr} as ${2:name}:\n    $0"),
                (
                    "try",
                    "try/except",
                    "try:\n    $1\nexcept ${2:Exception} as ${3:e}:\n    $0",
                ),
                ("main", "main guard", "if __name__ == \"__main__\":\n    $0"),
                ("print", "print", "print($0)"),
            ],
        ),
        "javascript" | "typescript" => (
            &[
                "const",
                "let",
                "var",
                "function",
                "return",
                "if",
                "else",
                "for",
                "while",
                "class",
                "extends",
                "new",
                "import",
                "export",
                "from",
                "default",
                "async",
                "await",
                "try",
                "catch",
                "finally",
                "throw",
                "typeof",
                "instanceof",
                "in",
                "of",
                "switch",
                "case",
                "break",
                "continue",
                "this",
                "null",
                "undefined",
                "true",
                "false",
                "interface",
                "type",
                "enum",
                "implements",
                "readonly",
            ],
            &[
                ("fn", "function", "function ${1:name}(${2}) {\n  $0\n}"),
                (
                    "afn",
                    "arrow function",
                    "const ${1:name} = (${2}) => {\n  $0\n};",
                ),
                (
                    "forof",
                    "for..of",
                    "for (const ${1:item} of ${2:items}) {\n  $0\n}",
                ),
                (
                    "try",
                    "try/catch",
                    "try {\n  $1\n} catch (${2:error}) {\n  $0\n}",
                ),
                ("clg", "console.log", "console.log($0);"),
                (
                    "class",
                    "class",
                    "class ${1:Name} {\n  constructor(${2}) {\n    $0\n  }\n}",
                ),
            ],
        ),
        "csharp" => (
            &[
                "public",
                "private",
                "protected",
                "internal",
                "static",
                "void",
                "class",
                "interface",
                "struct",
                "enum",
                "namespace",
                "using",
                "return",
                "if",
                "else",
                "for",
                "foreach",
                "while",
                "new",
                "var",
                "async",
                "await",
                "Task",
                "string",
                "int",
                "bool",
                "null",
                "true",
                "false",
                "this",
                "base",
                "override",
                "virtual",
                "abstract",
                "sealed",
                "readonly",
                "const",
                "switch",
                "case",
                "break",
            ],
            &[
                ("cw", "Console.WriteLine", "Console.WriteLine($0);"),
                (
                    "prop",
                    "auto property",
                    "public ${1:string} ${2:Name} { get; set; }",
                ),
                (
                    "foreach",
                    "foreach loop",
                    "foreach (var ${1:item} in ${2:items})\n{\n    $0\n}",
                ),
                ("class", "class", "public class ${1:Name}\n{\n    $0\n}"),
                (
                    "try",
                    "try/catch",
                    "try\n{\n    $1\n}\ncatch (${2:Exception} ${3:ex})\n{\n    $0\n}",
                ),
            ],
        ),
        "go" => (
            &[
                "func",
                "var",
                "const",
                "type",
                "struct",
                "interface",
                "map",
                "chan",
                "go",
                "defer",
                "return",
                "if",
                "else",
                "for",
                "range",
                "switch",
                "case",
                "select",
                "package",
                "import",
                "break",
                "continue",
                "fallthrough",
                "nil",
                "true",
                "false",
            ],
            &[
                (
                    "func",
                    "function",
                    "func ${1:name}(${2}) ${3:error} {\n\t$0\n}",
                ),
                (
                    "forr",
                    "for range",
                    "for ${1:i}, ${2:v} := range ${3:items} {\n\t$0\n}",
                ),
                ("iferr", "if err != nil", "if err != nil {\n\treturn $0\n}"),
                ("fmt", "fmt.Println", "fmt.Println($0)"),
            ],
        ),
        "c" | "cpp" => (
            &[
                "int",
                "void",
                "char",
                "float",
                "double",
                "bool",
                "struct",
                "class",
                "enum",
                "return",
                "if",
                "else",
                "for",
                "while",
                "do",
                "switch",
                "case",
                "break",
                "continue",
                "static",
                "const",
                "unsigned",
                "sizeof",
                "typedef",
                "namespace",
                "template",
                "typename",
                "public",
                "private",
                "virtual",
                "override",
                "nullptr",
                "true",
                "false",
                "new",
                "delete",
                "auto",
                "include",
            ],
            &[
                (
                    "main",
                    "main function",
                    "int main() {\n    $0\n    return 0;\n}",
                ),
                (
                    "for",
                    "for loop",
                    "for (int ${1:i} = 0; $1 < ${2:n}; ++$1) {\n    $0\n}",
                ),
                ("printf", "printf", "printf(\"$0\\n\");"),
                ("struct", "struct", "struct ${1:Name} {\n    $0\n};"),
            ],
        ),
        "shell" => (
            &[
                "if", "then", "else", "elif", "fi", "for", "while", "do", "done", "case", "esac",
                "function", "return", "local", "export", "echo", "read", "shift", "exit", "set",
                "source",
            ],
            &[
                ("if", "if block", "if [[ ${1:condition} ]]; then\n  $0\nfi"),
                (
                    "for",
                    "for loop",
                    "for ${1:item} in ${2:items}; do\n  $0\ndone",
                ),
                ("fn", "function", "${1:name}() {\n  $0\n}"),
            ],
        ),
        "sql" => (
            &[
                "SELECT", "FROM", "WHERE", "JOIN", "LEFT", "INNER", "ON", "GROUP", "BY", "ORDER",
                "HAVING", "LIMIT", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE", "CREATE",
                "TABLE", "INDEX", "DROP", "ALTER", "AS", "AND", "OR", "NOT", "NULL", "COUNT",
                "DISTINCT",
            ],
            &[
                (
                    "sel",
                    "select query",
                    "SELECT ${1:*}\nFROM ${2:table}\nWHERE $0;",
                ),
                (
                    "ins",
                    "insert",
                    "INSERT INTO ${1:table} (${2:columns})\nVALUES ($0);",
                ),
            ],
        ),
        "markdown" => (
            &[],
            &[
                ("link", "link", "[${1:text}](${2:url})"),
                ("img", "image", "![${1:alt}](${2:path})"),
                ("code", "code block", "```${1:language}\n$0\n```"),
                (
                    "table",
                    "table",
                    "| ${1:Column} | ${2:Column} |\n| --- | --- |\n| $0 |  |",
                ),
            ],
        ),
        _ => (&[], &[]),
    }
}

impl App {
    /// Built-in completion items for the caret, ranked. Always returns
    /// something useful when the document or language has any vocabulary
    /// at all; empty only for a truly empty context.
    fn builtin_completion_items(&self, max_items: usize) -> Vec<CompletionItem> {
        let Some(editor) = self.editor() else {
            return Vec::new();
        };
        let (caret_line, caret_col) = editor.cursor();
        let (prefix_start, prefix) = self.word_prefix();
        let line_text = editor.doc.line_str(caret_line);
        let before: String = line_text.chars().take(prefix_start).collect();
        let member_context =
            before.ends_with('.') || before.ends_with("::") || before.ends_with("->");
        let path = editor.doc.path.clone();
        let language = completion_language(path.as_deref());
        let text: String = editor
            .doc
            .rope
            .to_string()
            .chars()
            .take(1_000_000)
            .collect();
        let mut candidates: Vec<BuiltinCandidate> = Vec::new();
        let push = |candidate: BuiltinCandidate, candidates: &mut Vec<BuiltinCandidate>| {
            if candidate.label != prefix {
                candidates.push(candidate);
            }
        };

        // Definitions in this document: the strongest signal.
        for symbol in crate::code_intel::outline(&text) {
            let Some(score) = prefix_score(&symbol.text, &prefix) else {
                continue;
            };
            let is_fn = symbol.kind == crate::code_intel::SymbolKind::Function;
            push(
                BuiltinCandidate {
                    label: symbol.text.clone(),
                    kind: symbol_kind_number(symbol.kind),
                    detail: format!(
                        "{} · {}",
                        symbol.kind.label(),
                        symbol.preview.chars().take(90).collect::<String>()
                    ),
                    insert_text: if is_fn {
                        format!("{}($1)$0", symbol.text)
                    } else {
                        symbol.text.clone()
                    },
                    snippet: is_fn,
                    score: score + 300 + if member_context && is_fn { 200 } else { 0 },
                },
                &mut candidates,
            );
        }

        // Member names actually used after ./::/-> in this document.
        if member_context {
            for (name, uses) in harvest_members(&text) {
                let Some(score) = prefix_score(&name, &prefix) else {
                    continue;
                };
                push(
                    BuiltinCandidate {
                        label: name.clone(),
                        kind: 2,
                        detail: format!("member · used {uses}× in this file"),
                        insert_text: name,
                        snippet: false,
                        score: score + 250 + (uses.min(20) as i64) * 5,
                    },
                    &mut candidates,
                );
            }
        }

        // Identifiers in this document, by frequency and proximity.
        for (name, (uses, distance)) in harvest_identifiers(&text, caret_line) {
            let Some(score) = prefix_score(&name, &prefix) else {
                continue;
            };
            let proximity = if distance == usize::MAX {
                0
            } else {
                (60i64 - (distance.min(60) as i64)).max(0)
            };
            push(
                BuiltinCandidate {
                    label: name.clone(),
                    kind: 6,
                    detail: format!(
                        "in this file · {uses} use{}",
                        if uses == 1 { "" } else { "s" }
                    ),
                    insert_text: name,
                    snippet: false,
                    score: score + (uses.min(30) as i64) * 4 + proximity,
                },
                &mut candidates,
            );
        }

        // Symbols from other open editors.
        for (index, other) in self.editors.iter().enumerate() {
            if index == self.active {
                continue;
            }
            let other_text: String = other.doc.rope.to_string().chars().take(400_000).collect();
            let source = other
                .doc
                .path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "open editor".into());
            for symbol in crate::code_intel::outline(&other_text) {
                let Some(score) = prefix_score(&symbol.text, &prefix) else {
                    continue;
                };
                let is_fn = symbol.kind == crate::code_intel::SymbolKind::Function;
                push(
                    BuiltinCandidate {
                        label: symbol.text.clone(),
                        kind: symbol_kind_number(symbol.kind),
                        detail: format!("{} · {source}", symbol.kind.label()),
                        insert_text: if is_fn {
                            format!("{}($1)$0", symbol.text)
                        } else {
                            symbol.text.clone()
                        },
                        snippet: is_fn,
                        score: score + 150,
                    },
                    &mut candidates,
                );
            }
        }

        // Workspace symbol index, when it has been built.
        if let Some(index) = &self.workspace_index {
            for entry in index.search(&prefix, 200) {
                let Some(score) = prefix_score(&entry.name, &prefix) else {
                    continue;
                };
                let is_fn = matches!(
                    entry.kind.as_str(),
                    "fn" | "func" | "def" | "function" | "method"
                );
                push(
                    BuiltinCandidate {
                        label: entry.name.clone(),
                        kind: if is_fn { 3 } else { 7 },
                        detail: format!("{} · {}:{}", entry.kind, entry.path, entry.line + 1),
                        insert_text: if is_fn {
                            format!("{}($1)$0", entry.name)
                        } else {
                            entry.name.clone()
                        },
                        snippet: is_fn,
                        score: score + 120,
                    },
                    &mut candidates,
                );
            }
        }

        // Language keywords and snippets (not in member position).
        if !member_context {
            let (keywords, snippets) = language_vocabulary(language);
            for keyword in keywords {
                let Some(score) = prefix_score(keyword, &prefix) else {
                    continue;
                };
                push(
                    BuiltinCandidate {
                        label: keyword.to_string(),
                        kind: 14,
                        detail: format!("{language} keyword"),
                        insert_text: keyword.to_string(),
                        snippet: false,
                        score: score + 40,
                    },
                    &mut candidates,
                );
            }
            if self.lsp_config().completion_snippets {
                for (label, detail, insert) in snippets {
                    let Some(score) = prefix_score(label, &prefix) else {
                        continue;
                    };
                    push(
                        BuiltinCandidate {
                            label: label.to_string(),
                            kind: 15,
                            detail: format!("snippet · {detail}"),
                            insert_text: insert.to_string(),
                            snippet: true,
                            score: score + 80,
                        },
                        &mut candidates,
                    );
                }
            }
        }

        // Dedupe by label keeping the best-scored source, then rank.
        candidates.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.label.cmp(&b.label)));
        let mut seen = std::collections::HashSet::new();
        candidates.retain(|c| seen.insert(c.label.clone()));
        candidates.truncate(max_items.max(1));
        let _ = caret_col;
        candidates
            .into_iter()
            .map(|c| CompletionItem {
                label: c.label.clone(),
                kind: c.kind,
                detail: c.detail,
                documentation: String::new(),
                insert_text: c.insert_text,
                snippet: c.snippet,
                filter_text: c.label,
                edit: None,
                additional_edits: Vec::new(),
                raw: Value::Null,
            })
            .collect()
    }

    /// Show built-in completions. True when a popup is now open.
    fn builtin_completion(&mut self) -> bool {
        let Some(editor) = self.editor() else {
            return false;
        };
        let (line, _) = editor.cursor();
        let path = editor.doc.path.clone().unwrap_or_default();
        let (prefix_start, prefix) = self.word_prefix();
        let max = self.lsp_config().completion_max_items;
        let items = self.builtin_completion_items(max);
        if items.is_empty() {
            return false;
        }
        let mut state = CompletionState {
            items,
            filtered: Vec::new(),
            selected: 0,
            path,
            line,
            prefix_start,
            prefix,
        };
        refilter_completion(&mut state);
        if state.filtered.is_empty() {
            return false;
        }
        self.lsp.completion = Some(state);
        self.lsp.status = "built-in completion".into();
        true
    }
}

#[cfg(test)]
mod builtin_completion_tests {
    use super::*;

    #[test]
    fn prefix_scoring_ranks_exact_then_prefix_then_fuzzy() {
        assert!(prefix_score("render", "render") > prefix_score("render_frame", "render"));
        assert!(prefix_score("render_frame", "ren") > prefix_score("frame_render", "ren"));
        assert!(prefix_score("foo_bar", "fb").is_some());
        assert!(prefix_score("FooBar", "fb").is_some());
        assert!(prefix_score("alpha", "zz").is_none());
        assert!(prefix_score("anything", "").is_some());
    }

    #[test]
    fn member_harvest_finds_dot_colon_and_arrow_members() {
        let members = harvest_members("a.render(); b::parse(); c->update(); x.render();");
        assert_eq!(members.get("render"), Some(&2));
        assert_eq!(members.get("parse"), Some(&1));
        assert_eq!(members.get("update"), Some(&1));
    }

    #[test]
    fn identifier_harvest_counts_and_proximity() {
        let ids = harvest_identifiers("alpha beta\nalpha gamma\nalpha", 2);
        assert_eq!(ids.get("alpha").map(|(n, d)| (*n, *d)), Some((3, 0)));
        assert_eq!(ids.get("beta").map(|(n, _)| *n), Some(1));
    }
}
