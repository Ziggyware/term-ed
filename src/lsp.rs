//! Generic Language Server Protocol client: JSON-RPC over stdio with
//! Content-Length framing, supervised spawn, request correlation with
//! timeouts/cancellation, server-to-client request handling and
//! publishDiagnostics intake. Servers are untrusted-ish: message size,
//! item counts and string lengths from payloads are capped, and every
//! request can time out. The UI thread never blocks on a server —
//! requests are tagged and responses arrive as events; a blocking API
//! exists for agent tools and tests running on worker threads.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::config::IntellisenseConfig;

/// Hard cap on one JSON-RPC message from a server.
pub const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
/// Cap on completion/diagnostic/symbol items taken from one payload.
pub const MAX_ITEMS: usize = 2000;
const MAX_TEXT: usize = 64 * 1024;

#[derive(Clone, Debug)]
pub enum LspEvent {
    Notification {
        server: String,
        method: String,
        params: Value,
    },
    Response {
        server: String,
        tag: String,
        result: Result<Value, String>,
    },
    Ready {
        server: String,
    },
    Crashed {
        server: String,
        reason: String,
    },
}

/// Language id for a path, by extension/filename. `None` = no server.
pub fn language_for_path(path: &Path) -> Option<&'static str> {
    let name = path.file_name()?.to_str()?;
    match name {
        "Cargo.toml" | "Cargo.lock" => return Some("toml"),
        _ => {}
    }
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "rs" => Some("rust"),
        "ts" | "tsx" | "mts" | "cts" => Some("typescript"),
        "js" | "jsx" | "mjs" | "cjs" => Some("javascript"),
        "py" | "pyi" => Some("python"),
        "go" => Some("go"),
        "c" | "h" => Some("c"),
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => Some("cpp"),
        "cs" => Some("csharp"),
        "toml" => Some("toml"),
        "json" | "jsonc" => Some("json"),
        "yaml" | "yml" => Some("yaml"),
        _ => None,
    }
}

/// Default server commands per language, in preference order.
pub fn server_candidates(language: &str) -> &'static [&'static [&'static str]] {
    match language {
        "rust" => &[&["rust-analyzer"]],
        "typescript" | "javascript" => &[&["typescript-language-server", "--stdio"]],
        "python" => &[&["pyright-langserver", "--stdio"], &["pylsp"]],
        "go" => &[&["gopls"]],
        "c" | "cpp" => &[&["clangd"]],
        "csharp" => &[&["csharp-ls"], &["omnisharp", "-lsp"]],
        "toml" => &[&["taplo", "lsp", "stdio"]],
        "json" => &[
            &["vscode-json-languageserver", "--stdio"],
            &["taplo", "lsp", "stdio"],
        ],
        "yaml" => &[&["yaml-language-server", "--stdio"]],
        _ => &[],
    }
}

/// Resolve the command for a language: config override wins (empty =
/// disabled), otherwise the first candidate found on PATH. `None` means
/// silent fallback to built-in code intelligence.
pub fn resolve_server(language: &str, config: &IntellisenseConfig) -> Option<Vec<String>> {
    if !config.enabled {
        return None;
    }
    if let Some(override_cmd) = config.servers.get(language) {
        let argv = crate::plugin::split_command(override_cmd);
        return (!argv.is_empty()).then_some(argv);
    }
    for candidate in server_candidates(language) {
        if crate::plugin::which_program(candidate[0]).is_some() {
            return Some(candidate.iter().map(|s| s.to_string()).collect());
        }
    }
    None
}

/// Workspace root for a file: nearest ancestor with the language's
/// project marker, else the editor workspace root.
pub fn find_root(path: &Path, language: &str, workspace: &Path) -> PathBuf {
    let markers: &[&str] = match language {
        "rust" | "toml" => &["Cargo.toml"],
        "typescript" | "javascript" | "json" => &["package.json", "tsconfig.json"],
        "python" => &["pyproject.toml", "setup.py", "requirements.txt"],
        "go" => &["go.mod"],
        "c" | "cpp" => &["compile_commands.json", "CMakeLists.txt"],
        "csharp" => &["*.sln", "*.csproj"],
        _ => &[],
    };
    let mut dir = path.parent();
    while let Some(d) = dir {
        for marker in markers {
            if let Some(ext) = marker.strip_prefix("*.") {
                if std::fs::read_dir(d).is_ok_and(|mut entries| {
                    entries.any(|e| e.is_ok_and(|e| e.path().extension().is_some_and(|x| x == ext)))
                }) {
                    return d.to_path_buf();
                }
            } else if d.join(marker).exists() {
                return d.to_path_buf();
            }
        }
        if d == workspace {
            break;
        }
        dir = d.parent();
    }
    workspace.to_path_buf()
}

pub fn path_to_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    let raw = path.to_string_lossy();
    // Windows canonicalize() yields verbatim paths (\\?\C:\... or
    // \\?\UNC\server\share\...). Left in, the URI becomes
    // file:////%3F/C:/... and servers reject it ("url is not a file").
    let stripped = if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.into_owned()
    };
    let text = stripped.replace('\\', "/");
    // UNC //server/share -> file://server/share (host form), not
    // file:////server/share.
    let text = text.strip_prefix("//").unwrap_or(&text);
    if !text.starts_with('/') && !stripped.starts_with(r"\\") {
        out.push('/');
    }
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' | b':' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = if rest.starts_with('/') {
        rest.to_string()
    } else {
        // file://host/path — only localhost/empty host is local.
        let (host, path) = rest.split_once('/')?;
        if !host.is_empty() && host != "localhost" {
            return None;
        }
        format!("/{path}")
    };
    let mut bytes = Vec::with_capacity(rest.len());
    let raw = rest.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%'
            && i + 2 < raw.len()
            && let Ok(v) = u8::from_str_radix(&rest[i + 1..i + 3], 16)
        {
            bytes.push(v);
            i += 3;
        } else {
            bytes.push(raw[i]);
            i += 1;
        }
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    // Windows file:///C:/... -> C:/...
    let text = if text.len() > 2 && text.as_bytes()[0] == b'/' && text.as_bytes()[2] == b':' {
        text[1..].to_string()
    } else {
        text
    };
    Some(PathBuf::from(text))
}

/// Convert a char column in `line` to an LSP character offset in the
/// negotiated encoding ("utf-8" = bytes, otherwise UTF-16 units).
pub fn char_col_to_lsp(line: &str, char_col: usize, encoding: &str) -> usize {
    let prefix: String = line.chars().take(char_col).collect();
    if encoding == "utf-8" {
        prefix.len()
    } else {
        prefix.encode_utf16().count()
    }
}

/// Convert an LSP character offset back to a char column.
pub fn lsp_col_to_char(line: &str, offset: usize, encoding: &str) -> usize {
    if encoding == "utf-8" {
        let mut bytes = 0;
        for (i, ch) in line.chars().enumerate() {
            if bytes >= offset {
                return i;
            }
            bytes += ch.len_utf8();
        }
        line.chars().count()
    } else {
        let mut units = 0;
        for (i, ch) in line.chars().enumerate() {
            if units >= offset {
                return i;
            }
            units += ch.len_utf16();
        }
        line.chars().count()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Diagnostic {
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    /// 1 error, 2 warning, 3 information, 4 hint.
    pub severity: u8,
    pub message: String,
    pub source: String,
}

pub fn parse_diagnostics(params: &Value) -> (String, Vec<Diagnostic>) {
    let uri = params
        .get("uri")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut out = Vec::new();
    if let Some(items) = params.get("diagnostics").and_then(Value::as_array) {
        for item in items.iter().take(MAX_ITEMS) {
            let range = item.get("range");
            let pos = |key: &str, field: &str| {
                range
                    .and_then(|r| r.get(key))
                    .and_then(|p| p.get(field))
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize
            };
            out.push(Diagnostic {
                line: pos("start", "line"),
                col: pos("start", "character"),
                end_line: pos("end", "line"),
                end_col: pos("end", "character"),
                severity: item
                    .get("severity")
                    .and_then(Value::as_u64)
                    .unwrap_or(1)
                    .clamp(1, 4) as u8,
                message: cap_text(item.get("message").and_then(Value::as_str).unwrap_or("")),
                source: cap_text(item.get("source").and_then(Value::as_str).unwrap_or("")),
            });
        }
    }
    (uri, out)
}

pub fn cap_text(text: &str) -> String {
    if text.len() <= MAX_TEXT {
        text.to_string()
    } else {
        let mut cut = MAX_TEXT;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text[..cut].to_string()
    }
}

#[derive(Clone, Debug, Default)]
pub struct TextEdit {
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub new_text: String,
}

pub fn parse_text_edit(value: &Value) -> Option<TextEdit> {
    let range = value.get("range")?;
    let pos = |key: &str, field: &str| {
        range
            .get(key)
            .and_then(|p| p.get(field))
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize
    };
    Some(TextEdit {
        line: pos("start", "line"),
        col: pos("start", "character"),
        end_line: pos("end", "line"),
        end_col: pos("end", "character"),
        new_text: cap_text(value.get("newText").and_then(Value::as_str)?),
    })
}

pub fn parse_text_edits(value: &Value) -> Vec<TextEdit> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .take(MAX_ITEMS)
                .filter_map(parse_text_edit)
                .collect()
        })
        .unwrap_or_default()
}

/// WorkspaceEdit -> (uri, edits) pairs, from both `changes` and
/// `documentChanges` shapes.
pub fn parse_workspace_edit(value: &Value) -> Vec<(String, Vec<TextEdit>)> {
    let mut out = Vec::new();
    if let Some(changes) = value.get("changes").and_then(Value::as_object) {
        for (uri, edits) in changes.iter().take(256) {
            out.push((uri.clone(), parse_text_edits(edits)));
        }
    }
    if let Some(docs) = value.get("documentChanges").and_then(Value::as_array) {
        for doc in docs.iter().take(256) {
            if let Some(uri) = doc
                .get("textDocument")
                .and_then(|t| t.get("uri"))
                .and_then(Value::as_str)
            {
                out.push((
                    uri.to_string(),
                    parse_text_edits(doc.get("edits").unwrap_or(&Value::Null)),
                ));
            }
        }
    }
    out
}

#[derive(Clone, Debug, Default)]
pub struct Location {
    pub uri: String,
    pub line: usize,
    pub col: usize,
}

pub fn parse_locations(value: &Value) -> Vec<Location> {
    let one = |v: &Value| -> Option<Location> {
        // Location or LocationLink.
        let uri = v
            .get("uri")
            .or_else(|| v.get("targetUri"))
            .and_then(Value::as_str)?;
        let range = v
            .get("range")
            .or_else(|| v.get("targetSelectionRange"))
            .or_else(|| v.get("targetRange"))?;
        Some(Location {
            uri: uri.to_string(),
            line: range
                .get("start")
                .and_then(|p| p.get("line"))
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize,
            col: range
                .get("start")
                .and_then(|p| p.get("character"))
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize,
        })
    };
    match value {
        Value::Array(items) => items.iter().take(MAX_ITEMS).filter_map(one).collect(),
        Value::Object(_) => one(value).into_iter().collect(),
        _ => Vec::new(),
    }
}

#[derive(Clone, Debug, Default)]
pub struct CompletionItem {
    pub label: String,
    pub kind: u64,
    pub detail: String,
    pub documentation: String,
    pub insert_text: String,
    pub snippet: bool,
    pub filter_text: String,
    pub edit: Option<TextEdit>,
    pub additional_edits: Vec<TextEdit>,
    /// Raw item, sent back for completionItem/resolve.
    pub raw: Value,
}

pub fn parse_completion_items(value: &Value, max_items: usize) -> Vec<CompletionItem> {
    let items = match value {
        Value::Array(items) => items.clone(),
        Value::Object(_) => value
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    items
        .iter()
        .take(max_items.min(MAX_ITEMS))
        .filter_map(|item| {
            let label = item.get("label").and_then(Value::as_str)?;
            let documentation = match item.get("documentation") {
                Some(Value::String(s)) => cap_text(s),
                Some(obj) => cap_text(obj.get("value").and_then(Value::as_str).unwrap_or("")),
                None => String::new(),
            };
            let edit = item.get("textEdit").and_then(parse_text_edit);
            Some(CompletionItem {
                label: cap_text(label),
                kind: item.get("kind").and_then(Value::as_u64).unwrap_or(0),
                detail: cap_text(item.get("detail").and_then(Value::as_str).unwrap_or("")),
                documentation,
                insert_text: cap_text(
                    item.get("insertText")
                        .and_then(Value::as_str)
                        .unwrap_or(label),
                ),
                snippet: item.get("insertTextFormat").and_then(Value::as_u64) == Some(2),
                filter_text: cap_text(
                    item.get("filterText")
                        .and_then(Value::as_str)
                        .unwrap_or(label),
                ),
                edit,
                additional_edits: item
                    .get("additionalTextEdits")
                    .map(parse_text_edits)
                    .unwrap_or_default(),
                raw: item.clone(),
            })
        })
        .collect()
}

pub fn completion_kind_label(kind: u64) -> &'static str {
    match kind {
        1 => "text",
        2 => "method",
        3 => "function",
        4 => "constructor",
        5 => "field",
        6 => "variable",
        7 => "class",
        8 => "interface",
        9 => "module",
        10 => "property",
        11 => "unit",
        12 => "value",
        13 => "enum",
        14 => "keyword",
        15 => "snippet",
        16 => "color",
        17 => "file",
        18 => "reference",
        19 => "folder",
        20 => "enum member",
        21 => "constant",
        22 => "struct",
        23 => "event",
        24 => "operator",
        25 => "type",
        _ => "",
    }
}

/// Expand an LSP snippet into plain text plus tabstop char offsets
/// (relative to the insertion start), in visit order ($1..$n, then $0).
pub fn expand_snippet(snippet: &str) -> (String, Vec<(usize, usize)>) {
    let mut text = String::new();
    let mut stops: Vec<(u64, usize, usize)> = Vec::new();
    let chars: Vec<char> = snippet.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() && matches!(chars[i + 1], '$' | '}' | '\\') {
            text.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if c == '$' {
            // $1, ${1}, ${1:placeholder}, $0, ${TM_FILENAME} variables.
            let (num, placeholder, next) = parse_tabstop(&chars, i);
            if let Some(next) = next {
                let start = text.chars().count();
                text.push_str(&placeholder);
                let end = text.chars().count();
                if let Some(num) = num {
                    stops.push((num, start, end));
                }
                i = next;
                continue;
            }
        }
        text.push(c);
        i += 1;
    }
    stops.sort_by_key(|(num, _, _)| if *num == 0 { u64::MAX } else { *num });
    (text, stops.into_iter().map(|(_, s, e)| (s, e)).collect())
}

fn parse_tabstop(chars: &[char], at: usize) -> (Option<u64>, String, Option<usize>) {
    let mut i = at + 1;
    if i >= chars.len() {
        return (None, String::new(), None);
    }
    if chars[i].is_ascii_digit() {
        let start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        let num: u64 = chars[start..i]
            .iter()
            .collect::<String>()
            .parse()
            .unwrap_or(0);
        return (Some(num), String::new(), Some(i));
    }
    if chars[i] != '{' {
        // Bare variable $TM_FILENAME: expands to empty (unknown here).
        if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            return (None, String::new(), Some(i));
        }
        return (None, String::new(), None);
    }
    i += 1;
    let start = i;
    while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
        i += 1;
    }
    let name: String = chars[start..i].iter().collect();
    let mut placeholder = String::new();
    if i < chars.len() && chars[i] == ':' {
        i += 1;
        let mut depth = 1;
        while i < chars.len() {
            match chars[i] {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                c => {
                    if depth == 1 {
                        placeholder.push(c);
                    }
                }
            }
            i += 1;
        }
    } else if i < chars.len() && chars[i] == '|' {
        // Choice: take the first option.
        i += 1;
        while i < chars.len() && chars[i] != '|' && chars[i] != '}' {
            if chars[i] == ',' && placeholder.is_empty() {
                // keep scanning to the closing |
            } else if !placeholder.contains(',') {
                placeholder.push(chars[i]);
            }
            i += 1;
        }
        placeholder = placeholder.split(',').next().unwrap_or("").to_string();
        while i < chars.len() && chars[i] != '}' {
            i += 1;
        }
    }
    if i < chars.len() && chars[i] == '}' {
        let num = name.parse::<u64>().ok();
        return (num, placeholder, Some(i + 1));
    }
    (None, String::new(), None)
}

struct Pending {
    tag: Option<String>,
    reply: Option<Sender<Result<Value, String>>>,
}

struct Inner {
    writer: Mutex<Option<ChildStdin>>,
    pending: Mutex<HashMap<i64, Pending>>,
    next_id: Mutex<i64>,
    ready: Mutex<bool>,
    queued: Mutex<Vec<Value>>,
    capabilities: Mutex<Value>,
    encoding: Mutex<String>,
    config: IntellisenseConfig,
}

pub struct LspClient {
    pub language: String,
    pub root: PathBuf,
    pub command: Vec<String>,
    inner: Arc<Inner>,
    child: Mutex<Option<Child>>,
    events: Sender<LspEvent>,
}

fn frame(value: &Value) -> Vec<u8> {
    let body = value.to_string();
    format!("Content-Length: {}\r\n\r\n{}", body.len(), body).into_bytes()
}

fn client_capabilities(config: &IntellisenseConfig) -> Value {
    json!({
        "general": { "positionEncodings": ["utf-8", "utf-16"] },
        "workspace": {
            "applyEdit": true,
            "configuration": true,
            "workspaceFolders": true,
            "symbol": { "symbolKind": { "valueSet": (1..=26).collect::<Vec<_>>() } },
            "executeCommand": { "dynamicRegistration": false }
        },
        "textDocument": {
            "synchronization": { "didSave": true },
            "completion": {
                "completionItem": {
                    "snippetSupport": config.completion_snippets,
                    "documentationFormat": ["markdown", "plaintext"],
                    "resolveSupport": { "properties": ["documentation", "detail", "additionalTextEdits"] }
                },
                "completionItemKind": { "valueSet": (1..=25).collect::<Vec<_>>() }
            },
            "hover": { "contentFormat": ["markdown", "plaintext"] },
            "signatureHelp": {
                "signatureInformation": {
                    "documentationFormat": ["markdown", "plaintext"],
                    "parameterInformation": { "labelOffsetSupport": true }
                }
            },
            "definition": { "linkSupport": true },
            "typeDefinition": { "linkSupport": true },
            "implementation": { "linkSupport": true },
            "references": {},
            "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
            "rename": { "prepareSupport": true },
            "codeAction": {
                "codeActionLiteralSupport": {
                    "codeActionKind": { "valueSet": ["", "quickfix", "refactor", "source"] }
                },
                "resolveSupport": { "properties": ["edit"] }
            },
            "formatting": {},
            "rangeFormatting": {},
            "publishDiagnostics": { "relatedInformation": true },
            "inlayHint": {},
            "semanticTokens": {
                "requests": { "full": true },
                "tokenTypes": [
                    "namespace","type","class","enum","interface","struct","typeParameter",
                    "parameter","variable","property","enumMember","event","function","method",
                    "macro","keyword","modifier","comment","string","number","regexp","operator",
                    "decorator"
                ],
                "tokenModifiers": [
                    "declaration","definition","readonly","static","deprecated","abstract",
                    "async","modification","documentation","defaultLibrary"
                ],
                "formats": ["relative"]
            }
        },
        "window": { "workDoneProgress": true }
    })
}

/// Settings section a server asks for via workspace/configuration.
fn configuration_for(language: &str, config: &IntellisenseConfig) -> Value {
    match language {
        "rust" => json!({
            "cargo": {
                "allFeatures": config.rust_all_features,
                "features": config.rust_features
            },
            "check": { "command": if config.rust_check == "none" { Value::Null } else { json!(config.rust_check) } },
            "procMacro": { "enable": config.rust_proc_macro },
            "completion": {
                "autoimport": { "enable": config.rust_autoimport },
                "postfix": { "enable": config.rust_postfix }
            },
            "diagnostics": { "enable": config.diagnostics },
            "inlayHints": {
                "typeHints": { "enable": config.inlay_hints },
                "parameterHints": { "enable": config.inlay_hints },
                "chainingHints": { "enable": config.inlay_hints }
            }
        }),
        _ => json!({}),
    }
}

impl LspClient {
    /// Spawn a server and begin the initialize handshake on a background
    /// thread. Notifications/requests issued before Ready are queued.
    pub fn spawn(
        language: &str,
        command: Vec<String>,
        root: PathBuf,
        config: IntellisenseConfig,
        events: Sender<LspEvent>,
    ) -> Result<Arc<Self>, String> {
        let mut cmd = Command::new(&command[0]);
        cmd.args(&command[1..])
            .current_dir(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        crate::process_guard::configure(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", command[0]))?;
        let stdin = child.stdin.take().ok_or("server stdin unavailable")?;
        let stdout = child.stdout.take().ok_or("server stdout unavailable")?;
        let inner = Arc::new(Inner {
            writer: Mutex::new(Some(stdin)),
            pending: Mutex::new(HashMap::new()),
            next_id: Mutex::new(1),
            ready: Mutex::new(false),
            queued: Mutex::new(Vec::new()),
            capabilities: Mutex::new(Value::Null),
            encoding: Mutex::new("utf-16".into()),
            config,
        });
        let client = Arc::new(Self {
            language: language.to_string(),
            root,
            command,
            inner: inner.clone(),
            child: Mutex::new(Some(child)),
            events: events.clone(),
        });
        // Reader thread.
        {
            let inner = inner.clone();
            let events = events.clone();
            let language = language.to_string();
            std::thread::spawn(move || reader_loop(stdout, inner, events, language));
        }
        // Initialize handshake (blocking request on its own thread).
        {
            let client = client.clone();
            std::thread::spawn(move || {
                let params = json!({
                    "processId": std::process::id(),
                    "rootUri": path_to_uri(&client.root),
                    "workspaceFolders": [{
                        "uri": path_to_uri(&client.root),
                        "name": client.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                    }],
                    "capabilities": client_capabilities(&client.inner.config),
                    "initializationOptions": configuration_for(&client.language, &client.inner.config)
                });
                match client.request_blocking_inner(
                    "initialize",
                    params,
                    Duration::from_secs(30),
                    true,
                ) {
                    Ok(result) => {
                        if let Some(enc) = result
                            .get("capabilities")
                            .and_then(|c| c.get("positionEncoding"))
                            .and_then(Value::as_str)
                        {
                            *client.inner.encoding.lock().unwrap() = enc.to_string();
                        }
                        *client.inner.capabilities.lock().unwrap() =
                            result.get("capabilities").cloned().unwrap_or(Value::Null);
                        client.write(
                            &json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
                        );
                        *client.inner.ready.lock().unwrap() = true;
                        let queued: Vec<Value> =
                            std::mem::take(&mut client.inner.queued.lock().unwrap());
                        for message in queued {
                            client.write(&message);
                        }
                        let _ = client.events.send(LspEvent::Ready {
                            server: client.language.clone(),
                        });
                    }
                    Err(reason) => {
                        let _ = client.events.send(LspEvent::Crashed {
                            server: client.language.clone(),
                            reason: format!("initialize failed: {reason}"),
                        });
                        client.kill();
                    }
                }
            });
        }
        Ok(client)
    }

    pub fn is_ready(&self) -> bool {
        *self.inner.ready.lock().unwrap()
    }

    pub fn encoding(&self) -> String {
        self.inner.encoding.lock().unwrap().clone()
    }

    /// Text sync kind: 0 none, 1 full, 2 incremental.
    pub fn sync_kind(&self) -> u64 {
        let caps = self.inner.capabilities.lock().unwrap();
        match caps.get("textDocumentSync") {
            Some(Value::Number(n)) => n.as_u64().unwrap_or(1),
            Some(obj) => obj.get("change").and_then(Value::as_u64).unwrap_or(1),
            None => 1,
        }
    }

    pub fn supports(&self, capability: &str) -> bool {
        let caps = self.inner.capabilities.lock().unwrap();
        caps.get(capability)
            .is_some_and(|v| !v.is_null() && v != &json!(false))
    }

    fn write(&self, message: &Value) {
        if let Some(stdin) = self.inner.writer.lock().unwrap().as_mut() {
            let _ = stdin.write_all(&frame(message));
            let _ = stdin.flush();
        }
    }

    fn send(&self, message: Value) {
        if self.is_ready() {
            self.write(&message);
        } else {
            self.inner.queued.lock().unwrap().push(message);
        }
    }

    pub fn notify(&self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// Async request; the response arrives as `LspEvent::Response` with
    /// `tag`. Returns the request id for cancellation.
    pub fn request_async(&self, tag: &str, method: &str, params: Value) -> i64 {
        let id = {
            let mut next = self.inner.next_id.lock().unwrap();
            let id = *next;
            *next += 1;
            id
        };
        self.inner.pending.lock().unwrap().insert(
            id,
            Pending {
                tag: Some(tag.to_string()),
                reply: None,
            },
        );
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    pub fn cancel(&self, id: i64) {
        self.inner.pending.lock().unwrap().remove(&id);
        self.notify("$/cancelRequest", json!({"id": id}));
    }

    /// Blocking request for worker threads (agent tools, tests).
    pub fn request_blocking(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        self.request_blocking_inner(method, params, timeout, false)
    }

    fn request_blocking_inner(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        bypass_queue: bool,
    ) -> Result<Value, String> {
        let (tx, rx) = channel::<Result<Value, String>>();
        let id = {
            let mut next = self.inner.next_id.lock().unwrap();
            let id = *next;
            *next += 1;
            id
        };
        self.inner.pending.lock().unwrap().insert(
            id,
            Pending {
                tag: None,
                reply: Some(tx),
            },
        );
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if bypass_queue {
            self.write(&message);
        } else {
            self.send(message);
        }
        match rx.recv_timeout(timeout) {
            Ok(result) => result,
            Err(_) => {
                self.cancel(id);
                Err(format!("{method} timed out"))
            }
        }
    }

    /// Wait until the initialize handshake completes.
    pub fn wait_ready(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.is_ready() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.is_ready()
    }

    pub fn shutdown(&self) {
        if self.is_ready() {
            let _ = self.request_blocking("shutdown", Value::Null, Duration::from_secs(2));
            self.notify("exit", Value::Null);
        }
        self.kill();
    }

    pub fn kill(&self) {
        *self.inner.writer.lock().unwrap() = None;
        if let Some(mut child) = self.child.lock().unwrap().take() {
            crate::process_guard::terminate(&mut child);
        }
    }

    pub fn is_alive(&self) -> bool {
        match self.child.lock().unwrap().as_mut() {
            Some(child) => child.try_wait().is_ok_and(|s| s.is_none()),
            None => false,
        }
    }
}

fn reader_loop(
    stdout: std::process::ChildStdout,
    inner: Arc<Inner>,
    events: Sender<LspEvent>,
    language: String,
) {
    let mut reader = BufReader::new(stdout);
    let reason = loop {
        match read_message(&mut reader) {
            Ok(Some(message)) => handle_message(&message, &inner, &events, &language),
            Ok(None) => break "server exited".to_string(),
            Err(e) => break e,
        }
    };
    // Fail every pending request so waiters do not hang.
    let pending: Vec<Pending> = inner
        .pending
        .lock()
        .unwrap()
        .drain()
        .map(|(_, p)| p)
        .collect();
    for p in pending {
        if let Some(reply) = p.reply {
            let _ = reply.send(Err(reason.clone()));
        } else if let Some(tag) = p.tag {
            let _ = events.send(LspEvent::Response {
                server: language.clone(),
                tag,
                result: Err(reason.clone()),
            });
        }
    }
    let _ = events.send(LspEvent::Crashed {
        server: language,
        reason,
    });
}

/// Read one Content-Length framed message. Oversize or malformed frames
/// are errors (the server is then treated as crashed), never allocations
/// sized by an untrusted length beyond the cap.
fn read_message(
    reader: &mut BufReader<std::process::ChildStdout>,
) -> Result<Option<Value>, String> {
    let mut content_length: Option<usize> = None;
    loop {
        let mut line = String::new();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("server read failed: {e}"))?;
        if n == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("Content-Length")
        {
            content_length = value.trim().parse::<usize>().ok();
        }
    }
    let length = content_length.ok_or("missing Content-Length from server")?;
    if length > MAX_MESSAGE_BYTES {
        return Err(format!(
            "server message of {length} bytes exceeds the {MAX_MESSAGE_BYTES} cap"
        ));
    }
    let mut body = vec![0u8; length];
    reader
        .read_exact(&mut body)
        .map_err(|e| format!("server read failed: {e}"))?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|e| format!("malformed server JSON: {e}"))
}

fn handle_message(message: &Value, inner: &Arc<Inner>, events: &Sender<LspEvent>, language: &str) {
    let id = message.get("id").and_then(Value::as_i64);
    let method = message.get("method").and_then(Value::as_str);
    match (id, method) {
        (Some(id), Some(method)) => {
            // Server -> client request.
            let (result, error) =
                answer_server_request(method, message.get("params"), inner, events, language);
            let response = if let Some(error) = error {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": error}})
            } else {
                json!({"jsonrpc": "2.0", "id": id, "result": result})
            };
            if let Some(stdin) = inner.writer.lock().unwrap().as_mut() {
                let _ = stdin.write_all(&frame(&response));
                let _ = stdin.flush();
            }
        }
        (Some(id), None) => {
            if let Some(pending) = inner.pending.lock().unwrap().remove(&id) {
                let result = if let Some(error) = message.get("error") {
                    Err(error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("server error")
                        .to_string())
                } else {
                    Ok(message.get("result").cloned().unwrap_or(Value::Null))
                };
                if let Some(reply) = pending.reply {
                    let _ = reply.send(result);
                } else if let Some(tag) = pending.tag {
                    let _ = events.send(LspEvent::Response {
                        server: language.to_string(),
                        tag,
                        result,
                    });
                }
            }
        }
        (None, Some(method)) => {
            let _ = events.send(LspEvent::Notification {
                server: language.to_string(),
                method: method.to_string(),
                params: message.get("params").cloned().unwrap_or(Value::Null),
            });
        }
        _ => {}
    }
}

fn answer_server_request(
    method: &str,
    params: Option<&Value>,
    inner: &Arc<Inner>,
    events: &Sender<LspEvent>,
    language: &str,
) -> (Value, Option<String>) {
    match method {
        "workspace/configuration" => {
            let items = params
                .and_then(|p| p.get("items"))
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(1)
                .min(64);
            let section = configuration_for(language, &inner.config);
            (
                Value::Array((0..items).map(|_| section.clone()).collect()),
                None,
            )
        }
        "window/workDoneProgress/create"
        | "client/registerCapability"
        | "client/unregisterCapability"
        | "window/showMessageRequest"
        | "window/showDocument" => (Value::Null, None),
        "workspace/applyEdit" => {
            // Surface to the app, which applies it through the editor's
            // undoable edit path; report not-applied synchronously.
            let _ = events.send(LspEvent::Notification {
                server: language.to_string(),
                method: "workspace/applyEdit".into(),
                params: params.cloned().unwrap_or(Value::Null),
            });
            (json!({"applied": false}), None)
        }
        other => (
            Value::Null,
            Some(format!("unsupported client method {other}")),
        ),
    }
}
