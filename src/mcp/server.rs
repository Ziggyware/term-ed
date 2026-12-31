//! term-ed AS an MCP server: other agents (Claude Code, Cursor, VS Code,
//! Zed) call term-ed's editor/workspace tools over stdio or loopback
//! streamable HTTP with a bearer token.
//!
//! The wire layer is transport-agnostic: [`handle_message`] maps one
//! JSON-RPC message to an optional reply against a [`ToolExecutor`].
//! [`WorkspaceExecutor`] is the standalone executor (path-jailed file
//! tools, writes/exec off unless explicitly enabled); the live editor
//! can supply its own executor reusing `tool_bridge::tools` definitions
//! so external agents see live buffers. Registration writers merge a
//! `term-ed` entry into each client's config JSON — never clobbering
//! other servers, backing up the file first, refusing unparseable JSON.
//!
//! Honest limits: the HTTP variant is request/response only (no GET SSE
//! stream, 405), one request per connection, and the `--mcp-server`
//! CLI flag that registration entries point at still needs wiring in
//! `main.rs` (outside this packet's file ownership) to call
//! [`serve_stdio`] / [`serve_loopback_http`].

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use crate::core::mcp_hub::{AuthorityLevel, classify_tool_authority};
use crate::mcp::client::PROTOCOL_VERSION;
use crate::mcp::tools::standard_mcp_tools;
use crate::mcp::types::{McpContent, McpTool, McpToolResult};

/// What the server exposes. Implementors: [`WorkspaceExecutor`] here, or
/// the live editor (tool_bridge definitions + buffer-backed calls).
pub trait ToolExecutor: Send {
    fn tools(&self) -> Vec<McpTool>;
    /// Returns MCP `content` array (or a plain string, wrapped for you
    /// by [`handle_message`] if you return `{"text": …}` — no: return
    /// content blocks; use [`text_content`]).
    fn call(&mut self, name: &str, arguments: &Value) -> Result<Value, String>;
    fn resources(&self) -> Vec<Value> {
        Vec::new()
    }
    fn read_resource(&mut self, _uri: &str) -> Result<Value, String> {
        Err("resources not provided by this executor".into())
    }
    fn prompts(&self) -> Vec<Value> {
        Vec::new()
    }
    fn get_prompt(&mut self, _name: &str, _arguments: &Value) -> Result<Value, String> {
        Err("prompts not provided by this executor".into())
    }
}

pub fn text_content(text: impl Into<String>) -> Value {
    json!([{ "type": "text", "text": text.into() }])
}

#[derive(Default)]
pub struct ServerState {
    pub initialized: bool,
    pub client_info: Value,
    pub calls: u64,
}

/// Map one JSON-RPC message to a reply (`None` for notifications).
pub fn handle_message(
    executor: &mut dyn ToolExecutor,
    state: &mut ServerState,
    msg: &Value,
) -> Option<Value> {
    let method = msg
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let id = msg.get("id").cloned();
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    if id.is_none() {
        if method == "notifications/initialized" {
            state.initialized = true;
        }
        return None;
    }
    let id = id.expect("checked");
    let reply = |result: Value| Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    let error = |code: i64, message: String| {
        Some(json!({
            "jsonrpc": "2.0", "id": id,
            "error": { "code": code, "message": message }
        }))
    };
    match method {
        "initialize" => {
            state.client_info = params.get("clientInfo").cloned().unwrap_or(Value::Null);
            reply(json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false },
                    "prompts": { "listChanged": false }
                },
                "serverInfo": { "name": "term-ed", "version": env!("CARGO_PKG_VERSION") }
            }))
        }
        "ping" => reply(json!({})),
        "tools/list" => reply(json!({
            "tools": executor.tools().iter().map(|t| json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": t.input_schema
            })).collect::<Vec<_>>()
        })),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            state.calls += 1;
            match executor.call(name, &arguments) {
                Ok(content) => reply(json!({ "content": content, "isError": false })),
                // Tool errors are results with isError, not protocol errors.
                Err(message) => reply(
                    serde_json::to_value(McpToolResult {
                        content: vec![McpContent::Text { text: message }],
                        is_error: true,
                    })
                    .unwrap_or_else(|_| json!({ "content": [], "isError": true })),
                ),
            }
        }
        "resources/list" => reply(json!({ "resources": executor.resources() })),
        "resources/templates/list" => reply(json!({ "resourceTemplates": [] })),
        "resources/read" => {
            let uri = params
                .get("uri")
                .and_then(Value::as_str)
                .unwrap_or_default();
            match executor.read_resource(uri) {
                Ok(contents) => reply(json!({ "contents": contents })),
                Err(message) => error(-32002, message),
            }
        }
        "prompts/list" => reply(json!({ "prompts": executor.prompts() })),
        "prompts/get" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match executor.get_prompt(name, &arguments) {
                Ok(result) => reply(result),
                Err(message) => error(-32602, message),
            }
        }
        other => error(-32601, format!("method not supported: {other}")),
    }
}

/// Serve newline-delimited JSON-RPC on stdio until EOF.
pub fn serve_stdio(
    executor: &mut dyn ToolExecutor,
    input: impl Read,
    mut output: impl Write,
) -> std::io::Result<ServerState> {
    let mut state = ServerState::default();
    for line in BufReader::new(input).lines() {
        let line = line?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(reply) = handle_message(executor, &mut state, &msg) {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(state)
}

// ---------- Workspace executor (standalone, path-jailed) ----------

pub struct WorkspaceExecutor {
    pub root: PathBuf,
    pub allow_write: bool,
    pub allow_exec: bool,
}

impl WorkspaceExecutor {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            allow_write: false,
            allow_exec: false,
        }
    }
    /// Resolve `rel` inside the root; rejects absolute paths and `..`
    /// escapes (lexically, then by canonical prefix when the file exists).
    fn jailed(&self, rel: &str) -> Result<PathBuf, String> {
        let rel_path = Path::new(rel);
        if rel_path.is_absolute() {
            return Err(format!("absolute paths not allowed: {rel}"));
        }
        let mut out = self.root.clone();
        for component in rel_path.components() {
            match component {
                Component::Normal(part) => out.push(part),
                Component::CurDir => {}
                _ => return Err(format!("path escapes workspace: {rel}")),
            }
        }
        if let (Ok(root), Ok(real)) = (self.root.canonicalize(), out.canonicalize())
            && !real.starts_with(&root)
        {
            return Err(format!("path escapes workspace: {rel}"));
        }
        Ok(out)
    }
    fn rel_display(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }
}

impl ToolExecutor for WorkspaceExecutor {
    fn tools(&self) -> Vec<McpTool> {
        standard_mcp_tools()
            .into_iter()
            .filter(|t| match t.name.as_str() {
                "edit_file" | "write_file" => self.allow_write,
                "run_command" => self.allow_exec,
                _ => true,
            })
            .collect()
    }

    fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let arg = |key: &str| args.get(key).and_then(Value::as_str);
        match name {
            "list_files" => {
                let dir = self.jailed(arg("path").unwrap_or("."))?;
                let mut out = Vec::new();
                collect_files(&dir, &self.root, 0, &mut out);
                out.sort();
                out.truncate(2000);
                Ok(text_content(out.join("\n")))
            }
            "read_file" => {
                let path = self.jailed(arg("path").ok_or("path required")?)?;
                let text = std::fs::read_to_string(&path)
                    .map_err(|e| format!("read {}: {e}", self.rel_display(&path)))?;
                let offset = args
                    .get("offset")
                    .and_then(Value::as_u64)
                    .unwrap_or(1)
                    .max(1) as usize;
                let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(2000) as usize;
                let slice: Vec<&str> = text
                    .lines()
                    .skip(offset - 1)
                    .take(limit.min(5000))
                    .collect();
                Ok(text_content(slice.join("\n")))
            }
            "search" => {
                let pattern = arg("pattern").ok_or("pattern required")?;
                let regex =
                    regex::Regex::new(pattern).map_err(|e| format!("invalid regex: {e}"))?;
                let dir = self.jailed(arg("path").unwrap_or("."))?;
                let mut files = Vec::new();
                collect_files(&dir, &self.root, 0, &mut files);
                let mut hits = Vec::new();
                for rel in files.iter().take(2000) {
                    let Ok(text) = std::fs::read_to_string(self.root.join(rel)) else {
                        continue;
                    };
                    if text.len() > 2 * 1024 * 1024 {
                        continue;
                    }
                    for (i, line) in text.lines().enumerate() {
                        if regex.is_match(line) {
                            hits.push(format!("{rel}:{}: {}", i + 1, line.trim()));
                            if hits.len() >= 500 {
                                break;
                            }
                        }
                    }
                    if hits.len() >= 500 {
                        break;
                    }
                }
                Ok(text_content(hits.join("\n")))
            }
            "edit_file" | "write_file" => {
                if !self.allow_write {
                    return Err("write tools disabled on this MCP server".into());
                }
                let path = self.jailed(arg("path").ok_or("path required")?)?;
                if name == "write_file" {
                    let content = arg("content").ok_or("content required")?;
                    if let Some(parent) = path.parent() {
                        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                    }
                    std::fs::write(&path, content).map_err(|e| e.to_string())?;
                    Ok(text_content(format!("wrote {}", self.rel_display(&path))))
                } else {
                    let old = arg("old_text").ok_or("old_text required")?;
                    let new = arg("new_text").ok_or("new_text required")?;
                    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
                    if text.matches(old).count() != 1 {
                        return Err("old_text must match exactly once".into());
                    }
                    std::fs::write(&path, text.replacen(old, new, 1)).map_err(|e| e.to_string())?;
                    Ok(text_content(format!("edited {}", self.rel_display(&path))))
                }
            }
            "run_command" => {
                if !self.allow_exec {
                    return Err("run_command disabled on this MCP server".into());
                }
                let command = arg("command").ok_or("command required")?;
                let output = if cfg!(windows) {
                    std::process::Command::new("cmd")
                        .args(["/C", command])
                        .current_dir(&self.root)
                        .output()
                } else {
                    std::process::Command::new("sh")
                        .args(["-c", command])
                        .current_dir(&self.root)
                        .output()
                }
                .map_err(|e| e.to_string())?;
                let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
                text.push_str(&String::from_utf8_lossy(&output.stderr));
                text.truncate(64 * 1024);
                Ok(text_content(format!(
                    "exit {}: {text}",
                    output.status.code().unwrap_or(-1)
                )))
            }
            other => Err(format!("unknown tool {other}")),
        }
    }

    fn resources(&self) -> Vec<Value> {
        vec![json!({
            "uri": "term-ed://workspace",
            "name": "workspace root",
            "description": "Workspace root path and top-level listing",
            "mimeType": "text/plain"
        })]
    }

    fn read_resource(&mut self, uri: &str) -> Result<Value, String> {
        if uri != "term-ed://workspace" {
            return Err(format!("unknown resource {uri}"));
        }
        let mut files = Vec::new();
        collect_files(&self.root, &self.root, 0, &mut files);
        files.sort();
        files.truncate(500);
        Ok(json!([{
            "uri": uri,
            "mimeType": "text/plain",
            "text": format!("root: {}\n{}", self.root.display(), files.join("\n"))
        }]))
    }
}

fn collect_files(dir: &Path, root: &Path, depth: usize, out: &mut Vec<String>) {
    if depth > 12 || out.len() > 5000 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == ".git" || name == "target" || name == "node_modules" {
            continue;
        }
        if path.is_dir() {
            collect_files(&path, root, depth + 1, out);
        } else if let Ok(rel) = path.strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

// ---------- Loopback HTTP variant (bearer-token auth) ----------

/// Random bearer token (hex). `/dev/urandom` where available, else a
/// time/pid mix — loopback-only either way, regenerated per launch.
pub fn generate_token() -> String {
    let mut bytes = [0u8; 24];
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        let _ = file.read_exact(&mut bytes);
    } else {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
            ^ (std::process::id() as u128) << 64;
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = (seed >> ((i % 16) * 8)) as u8 ^ (i as u8).wrapping_mul(0x9e);
        }
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn token_matches(expected: &str, presented: Option<&str>) -> bool {
    let Some(presented) = presented else {
        return false;
    };
    let presented = presented
        .strip_prefix("Bearer ")
        .or_else(|| presented.strip_prefix("bearer "))
        .unwrap_or(presented);
    // Constant-time over the longer length.
    let (a, b) = (expected.as_bytes(), presented.as_bytes());
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= (*a.get(i).unwrap_or(&0) ^ *b.get(i).unwrap_or(&0)) as usize;
    }
    diff == 0
}

/// Serve streamable-HTTP-ish JSON-RPC on 127.0.0.1:`port` (0 = ephemeral)
/// until `shutdown` is set. Returns the bound address immediately via
/// the spawned thread handle pattern: binds first, then serves on a
/// thread; the executor lives on that thread.
pub fn spawn_loopback_http(
    mut executor: Box<dyn ToolExecutor>,
    port: u16,
    token: String,
) -> std::io::Result<(
    std::net::SocketAddr,
    Arc<AtomicBool>,
    std::thread::JoinHandle<()>,
)> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    listener.set_nonblocking(true)?;
    let address = listener.local_addr()?;
    let shutdown = Arc::new(AtomicBool::new(false));
    let flag = shutdown.clone();
    let handle = std::thread::spawn(move || {
        let mut state = ServerState::default();
        let mut session_counter = 0u64;
        while !flag.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = handle_http_connection(
                        stream,
                        executor.as_mut(),
                        &mut state,
                        &token,
                        &mut session_counter,
                    );
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(_) => break,
            }
        }
    });
    Ok((address, shutdown, handle))
}

fn handle_http_connection(
    mut stream: TcpStream,
    executor: &mut dyn ToolExecutor,
    state: &mut ServerState,
    token: &str,
    session_counter: &mut u64,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(std::time::Duration::from_secs(30)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let mut content_length = 0usize;
    let mut authorization: Option<String> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            match name.trim().to_ascii_lowercase().as_str() {
                "content-length" => content_length = value.trim().parse().unwrap_or(0),
                "authorization" => authorization = Some(value.trim().to_string()),
                _ => {}
            }
        }
    }
    let respond = |stream: &mut TcpStream, status: u16, extra: &str, body: &str| {
        let _ = write!(
            stream,
            "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            match status {
                200 => "OK",
                202 => "Accepted",
                401 => "Unauthorized",
                405 => "Method Not Allowed",
                _ => "Error",
            },
            body.len()
        );
    };
    if !token_matches(token, authorization.as_deref()) {
        respond(&mut stream, 401, "", r#"{"error":"unauthorized"}"#);
        return Ok(());
    }
    if method != "POST" {
        // No standalone SSE stream (honest partial).
        respond(
            &mut stream,
            405,
            "",
            r#"{"error":"POST only; no SSE stream"}"#,
        );
        return Ok(());
    }
    let mut body = vec![0u8; content_length.min(16 * 1024 * 1024)];
    reader.read_exact(&mut body)?;
    let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
        respond(&mut stream, 400, "", r#"{"error":"invalid JSON"}"#);
        return Ok(());
    };
    let is_initialize = msg.get("method").and_then(Value::as_str) == Some("initialize");
    match handle_message(executor, state, &msg) {
        Some(reply) => {
            let extra = if is_initialize {
                *session_counter += 1;
                format!("Mcp-Session-Id: term-ed-{session_counter}\r\n")
            } else {
                String::new()
            };
            respond(&mut stream, 200, &extra, &reply.to_string());
        }
        None => respond(&mut stream, 202, "", ""),
    }
    Ok(())
}

// ---------- One-click registration into other clients' configs ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistrationTarget {
    Claude,
    Cursor,
    VsCode,
    Zed,
}

impl RegistrationTarget {
    /// Default config path for this client (project-local where the
    /// client supports it, else user-level). Caller may override.
    pub fn default_path(self, home: &Path, workspace: &Path) -> PathBuf {
        match self {
            Self::Claude => workspace.join(".mcp.json"),
            Self::Cursor => home.join(".cursor").join("mcp.json"),
            Self::VsCode => workspace.join(".vscode").join("mcp.json"),
            Self::Zed => home.join(".config").join("zed").join("settings.json"),
        }
    }
    fn container_key(self) -> &'static str {
        match self {
            Self::Claude | Self::Cursor => "mcpServers",
            Self::VsCode => "servers",
            Self::Zed => "context_servers",
        }
    }
}

/// The `term-ed` entry for a target. Stdio form points at
/// `command --mcp-server [--workspace <path>]`; HTTP form carries the
/// loopback URL + bearer header (VS Code/Claude/Cursor shapes; Zed
/// context_servers are stdio-only, so HTTP falls back to stdio there).
pub fn registration_entry(
    target: RegistrationTarget,
    command: &str,
    workspace: &Path,
    http: Option<(&str, &str)>, // (url, token)
) -> Value {
    if let Some((url, token)) = http
        && target != RegistrationTarget::Zed
    {
        return match target {
            RegistrationTarget::VsCode => json!({
                "type": "http", "url": url,
                "headers": { "Authorization": format!("Bearer {token}") }
            }),
            _ => json!({
                "url": url,
                "headers": { "Authorization": format!("Bearer {token}") }
            }),
        };
    }
    let args = json!(["--mcp-server", "--workspace", workspace.to_string_lossy()]);
    match target {
        RegistrationTarget::VsCode => json!({
            "type": "stdio", "command": command, "args": args
        }),
        RegistrationTarget::Zed => json!({
            "command": { "path": command, "args": args }
        }),
        _ => json!({ "command": command, "args": args }),
    }
}

/// Merge the `term-ed` entry into an existing config value. Other
/// servers and unrelated keys are preserved exactly; only our own key
/// is replaced. Non-object roots/containers are an error, never clobbered.
pub fn merge_registration(
    mut config: Value,
    target: RegistrationTarget,
    entry: Value,
) -> Result<Value, String> {
    if config.is_null() {
        config = json!({});
    }
    let root = config
        .as_object_mut()
        .ok_or("config root is not a JSON object; refusing to modify")?;
    let container = root
        .entry(target.container_key().to_string())
        .or_insert_with(|| json!({}));
    let container = container.as_object_mut().ok_or_else(|| {
        format!(
            "{} is not an object; refusing to modify",
            target.container_key()
        )
    })?;
    container.insert("term-ed".to_string(), entry);
    Ok(config)
}

/// Register in a config file: parse (missing = empty), merge, back up
/// the original to `<file>.bak-<unix>` if it existed, write pretty JSON.
/// Unparseable existing JSON is an error and the file is left untouched.
pub fn register_in_file(
    path: &Path,
    target: RegistrationTarget,
    entry: Value,
) -> Result<Option<PathBuf>, String> {
    let existing = match std::fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Value::Null,
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| format!("{} is not valid JSON ({e}); left untouched", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Null,
        Err(e) => return Err(format!("read {}: {e}", path.display())),
    };
    let merged = merge_registration(existing, target, entry)?;
    let backup = if path.exists() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let backup = path.with_extension(format!(
            "{}.bak-{stamp}",
            path.extension().and_then(|e| e.to_str()).unwrap_or("json")
        ));
        std::fs::copy(path, &backup).map_err(|e| format!("backup {}: {e}", path.display()))?;
        Some(backup)
    } else {
        None
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(&merged).map_err(|e| e.to_string())?;
    std::fs::write(path, format!("{text}\n"))
        .map_err(|e| format!("write {}: {e}", path.display()))?;
    Ok(backup)
}


// ---------- UE-389: server-mode tool catalog + scoped tokens ----------

/// One exposed editor tool in the server-mode catalog: what external
/// agents may call, its authority class, and whether this launch
/// actually enables it (writes/exec stay off unless opted in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerToolCatalogEntry {
    pub name: String,
    pub description: String,
    pub authority: AuthorityLevel,
    pub requires_policy: bool,
    pub enabled: bool,
    pub required_args: Vec<String>,
}

impl ServerToolCatalogEntry {
    pub fn line(&self) -> String {
        format!(
            "{} [{}]{} {}{}",
            self.name,
            self.authority.label(),
            if self.requires_policy { " policy" } else { "" },
            if self.enabled { "enabled" } else { "disabled" },
            if self.required_args.is_empty() {
                String::new()
            } else {
                format!(" (requires {})", self.required_args.join(", "))
            }
        )
    }
}

/// The catalog of tools term-ed exposes as an MCP server, classified
/// with the same authority heuristics the client side applies to other
/// servers — external agents get no unclassified surface.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerToolCatalog {
    pub entries: Vec<ServerToolCatalogEntry>,
}

impl ServerToolCatalog {
    /// Catalog from any executor's tool list (all listed = enabled).
    pub fn from_tools(tools: &[McpTool]) -> Self {
        Self {
            entries: tools
                .iter()
                .map(|tool| Self::entry(tool, true))
                .collect(),
        }
    }

    /// The standard workspace tool set with the launch's write/exec
    /// opt-ins reflected as disabled entries (visible, not callable),
    /// mirroring [`WorkspaceExecutor::tools`] filtering.
    pub fn standard(allow_write: bool, allow_exec: bool) -> Self {
        Self {
            entries: standard_mcp_tools()
                .iter()
                .map(|tool| {
                    let enabled = match tool.name.as_str() {
                        "edit_file" | "write_file" => allow_write,
                        "run_command" => allow_exec,
                        _ => true,
                    };
                    Self::entry(tool, enabled)
                })
                .collect(),
        }
    }

    fn entry(tool: &McpTool, enabled: bool) -> ServerToolCatalogEntry {
        let authority = classify_tool_authority(&tool.name, &tool.description, None, None);
        ServerToolCatalogEntry {
            name: tool.name.clone(),
            description: tool.description.clone(),
            authority,
            requires_policy: authority.requires_policy(),
            enabled,
            required_args: tool
                .input_schema
                .get("required")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    pub fn get(&self, name: &str) -> Option<&ServerToolCatalogEntry> {
        self.entries.iter().find(|e| e.name == name)
    }
    pub fn enabled_names(&self) -> Vec<&str> {
        self.entries
            .iter()
            .filter(|e| e.enabled)
            .map(|e| e.name.as_str())
            .collect()
    }
    /// `(authority, enabled count)` per class present, in lattice order.
    pub fn counts_by_authority(&self) -> Vec<(AuthorityLevel, usize)> {
        [
            AuthorityLevel::Read,
            AuthorityLevel::Draft,
            AuthorityLevel::Write,
            AuthorityLevel::Execute,
            AuthorityLevel::Delegate,
            AuthorityLevel::Payment,
        ]
        .into_iter()
        .filter_map(|level| {
            let count = self
                .entries
                .iter()
                .filter(|e| e.enabled && e.authority == level)
                .count();
            (count > 0).then_some((level, count))
        })
        .collect()
    }

    /// May `token` call `tool` at `now_unix`? Checks expiry, scope
    /// (allowlist + authority ceiling), and the launch's enabled set.
    /// Secret comparison is the caller's `matches_secret` step; this
    /// never sees or logs a secret value.
    pub fn authorize_call(
        &self,
        tool: &str,
        token: &ScopedToken,
        now_unix: u64,
    ) -> Result<&ServerToolCatalogEntry, TokenDenyReason> {
        let entry = self
            .get(tool)
            .ok_or_else(|| TokenDenyReason::UnknownTool {
                tool: tool.to_string(),
            })?;
        if token.is_expired(now_unix) {
            return Err(TokenDenyReason::Expired {
                token_id: token.id.clone(),
            });
        }
        if !entry.enabled {
            return Err(TokenDenyReason::ToolDisabled {
                tool: tool.to_string(),
            });
        }
        if !token.scope.tools.is_empty() && !token.scope.tools.iter().any(|t| t == tool) {
            return Err(TokenDenyReason::ToolNotInScope {
                tool: tool.to_string(),
            });
        }
        if entry.authority > token.scope.max_authority {
            return Err(TokenDenyReason::ScopeExceeded {
                tool: tool.to_string(),
                required: entry.authority,
                max: token.scope.max_authority,
            });
        }
        Ok(entry)
    }

    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "term-ed MCP server catalog: {} tools ({} enabled)",
            self.entries.len(),
            self.enabled_names().len()
        )];
        lines.extend(self.entries.iter().map(|e| format!("  {}", e.line())));
        lines
    }
    pub fn report(&self) -> String {
        self.lines().join("\n")
    }
}

/// What a scoped token may reach: an optional tool allowlist (empty =
/// every enabled tool at or below the authority ceiling) plus whether
/// resources/prompts are in scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenScope {
    pub tools: Vec<String>,
    pub max_authority: AuthorityLevel,
    pub allow_resources: bool,
    pub allow_prompts: bool,
}

impl TokenScope {
    pub fn read_only() -> Self {
        Self {
            tools: Vec::new(),
            max_authority: AuthorityLevel::Read,
            allow_resources: true,
            allow_prompts: true,
        }
    }
    pub fn label(&self) -> String {
        format!(
            "max {} · tools {} · resources {} · prompts {}",
            self.max_authority.label(),
            if self.tools.is_empty() {
                "all enabled".to_string()
            } else {
                self.tools.join(",")
            },
            if self.allow_resources { "yes" } else { "no" },
            if self.allow_prompts { "yes" } else { "no" }
        )
    }
}

/// Why a scoped-token call was refused, typed for surface rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenDenyReason {
    UnknownTool { tool: String },
    ToolDisabled { tool: String },
    ToolNotInScope { tool: String },
    ScopeExceeded {
        tool: String,
        required: AuthorityLevel,
        max: AuthorityLevel,
    },
    Expired { token_id: String },
    SecretMismatch,
}

impl TokenDenyReason {
    pub fn label(&self) -> String {
        match self {
            Self::UnknownTool { tool } => format!("unknown tool {tool}"),
            Self::ToolDisabled { tool } => {
                format!("tool {tool} is disabled in this server launch")
            }
            Self::ToolNotInScope { tool } => format!("tool {tool} is outside the token scope"),
            Self::ScopeExceeded {
                tool,
                required,
                max,
            } => format!(
                "tool {tool} needs {} authority, token ceiling is {}",
                required.label(),
                max.label()
            ),
            Self::Expired { token_id } => format!("token {token_id} has expired"),
            Self::SecretMismatch => "token secret does not match".into(),
        }
    }
}

/// Non-secret fingerprint of a token secret (FNV-1a hex). The secret
/// itself is never stored in this model, so reports/logs built from it
/// cannot leak it.
fn token_fingerprint(secret: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in secret.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// A scoped, expiring server-mode token. Holds only a fingerprint of
/// the secret; rotation issues a successor linked to its predecessor so
/// surfaces can show lineage without any secret value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedToken {
    pub id: String,
    pub scope: TokenScope,
    pub issued_unix: u64,
    pub expires_unix: Option<u64>,
    pub rotated_from: Option<String>,
    fingerprint: String,
}

impl ScopedToken {
    /// Issue a token for `secret` (fingerprinted, never retained).
    /// `ttl_secs: None` = no expiry (rotation still applies).
    pub fn issue(
        id: impl Into<String>,
        secret: &str,
        scope: TokenScope,
        issued_unix: u64,
        ttl_secs: Option<u64>,
    ) -> Self {
        Self {
            id: id.into(),
            scope,
            issued_unix,
            expires_unix: ttl_secs.map(|ttl| issued_unix.saturating_add(ttl)),
            rotated_from: None,
            fingerprint: token_fingerprint(secret),
        }
    }

    /// Constant-time secret check against the stored fingerprint.
    pub fn matches_secret(&self, presented: &str) -> bool {
        token_matches(&self.fingerprint, Some(&token_fingerprint(presented)))
    }

    pub fn is_expired(&self, now_unix: u64) -> bool {
        self.expires_unix.is_some_and(|expiry| now_unix >= expiry)
    }

    /// Rotation is due when expired, or when the token's age reaches
    /// `max_age_secs` (whichever the caller's policy hits first).
    pub fn needs_rotation(&self, now_unix: u64, max_age_secs: u64) -> bool {
        self.is_expired(now_unix)
            || now_unix.saturating_sub(self.issued_unix) >= max_age_secs
    }

    /// Issue the successor token (same scope, fresh secret/expiry),
    /// recording this token as its predecessor.
    pub fn rotate(
        &self,
        new_id: impl Into<String>,
        new_secret: &str,
        now_unix: u64,
        ttl_secs: Option<u64>,
    ) -> Self {
        let mut next = Self::issue(new_id, new_secret, self.scope.clone(), now_unix, ttl_secs);
        next.rotated_from = Some(self.id.clone());
        next
    }

    pub fn line(&self, now_unix: u64) -> String {
        format!(
            "token {} · {} · issued {} · {}{}",
            self.id,
            self.scope.label(),
            self.issued_unix,
            match self.expires_unix {
                Some(expiry) if self.is_expired(now_unix) => format!("expired at {expiry}"),
                Some(expiry) => format!("expires {expiry}"),
                None => "no expiry".to_string(),
            },
            match &self.rotated_from {
                Some(prev) => format!(" · rotated from {prev}"),
                None => String::new(),
            }
        )
    }
    pub fn lines(&self, now_unix: u64) -> Vec<String> {
        vec![self.line(now_unix)]
    }
    pub fn report(&self, now_unix: u64) -> String {
        self.line(now_unix)
    }
}

/// Human-readable registration plan: exactly which client config files
/// would be touched, in what transport form, exposing which catalog
/// under which token scope. Contains the token *id* only — never a
/// secret or fingerprint — so the plan is safe to show/log before the
/// user approves registration.
pub fn registration_plan_lines(
    targets: &[RegistrationTarget],
    home: &Path,
    command: &str,
    workspace: &Path,
    http_url: Option<&str>,
    catalog: &ServerToolCatalog,
    token: &ScopedToken,
    now_unix: u64,
) -> Vec<String> {
    let counts: Vec<String> = catalog
        .counts_by_authority()
        .iter()
        .map(|(level, count)| format!("{} {count}", level.label()))
        .collect();
    let mut lines = vec![
        format!(
            "register term-ed MCP server ({command}) for workspace {}",
            workspace.display()
        ),
        format!(
            "  exposes {} enabled tools ({})",
            catalog.enabled_names().len(),
            counts.join(", ")
        ),
        format!("  {}", token.line(now_unix)),
    ];
    for target in targets {
        let transport = match http_url {
            Some(url) if *target != RegistrationTarget::Zed => {
                format!("http {url} (bearer token id {})", token.id)
            }
            _ => "stdio (--mcp-server)".to_string(),
        };
        lines.push(format!(
            "  {:?}: merge 'term-ed' into {} via {transport}; other servers preserved, backup written first",
            target,
            target.default_path(home, workspace).display()
        ));
    }
    lines
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdio_round_trip_and_jail() {
        let dir = std::env::temp_dir().join(format!("term-ed-mcp-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "hello\nworld\n").unwrap();
        let mut executor = WorkspaceExecutor::new(dir.clone());
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"read_file\",\"arguments\":{\"path\":\"a.txt\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/call\",\"params\":{\"name\":\"read_file\",\"arguments\":{\"path\":\"../secret\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/call\",\"params\":{\"name\":\"write_file\",\"arguments\":{\"path\":\"b.txt\",\"content\":\"x\"}}}\n"
        );
        let mut output: Vec<u8> = Vec::new();
        let state = serve_stdio(&mut executor, input.as_bytes(), &mut output).unwrap();
        assert!(state.initialized);
        let replies: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(replies.len(), 5);
        assert_eq!(
            replies[2]["result"]["content"][0]["text"],
            json!("hello\nworld")
        );
        assert_eq!(replies[3]["result"]["isError"], json!(true)); // jail
        assert_eq!(replies[4]["result"]["isError"], json!(true)); // writes off
        let names: Vec<&str> = replies[1]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert!(names.contains(&"read_file") && !names.contains(&"write_file"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn registration_merge_never_clobbers() {
        let existing = json!({
            "mcpServers": { "other": { "command": "npx" } },
            "unrelated": true
        });
        let entry = registration_entry(
            RegistrationTarget::Claude,
            "/usr/bin/termed",
            Path::new("/home/u/proj"),
            None,
        );
        let merged = merge_registration(existing, RegistrationTarget::Claude, entry).unwrap();
        assert_eq!(merged["mcpServers"]["other"]["command"], json!("npx"));
        assert_eq!(merged["unrelated"], json!(true));
        assert_eq!(
            merged["mcpServers"]["term-ed"]["command"],
            json!("/usr/bin/termed")
        );
        // VS Code container + Zed shape.
        let merged = merge_registration(
            json!({}),
            RegistrationTarget::VsCode,
            registration_entry(
                RegistrationTarget::VsCode,
                "termed",
                Path::new("/p"),
                Some(("http://127.0.0.1:9/mcp", "tok")),
            ),
        )
        .unwrap();
        assert_eq!(merged["servers"]["term-ed"]["type"], json!("http"));
        let zed = registration_entry(RegistrationTarget::Zed, "termed", Path::new("/p"), None);
        assert_eq!(zed["command"]["path"], json!("termed"));
        assert!(merge_registration(json!([1]), RegistrationTarget::Claude, json!({})).is_err());
    }

    #[test]
    fn token_check() {
        assert!(token_matches("abc", Some("Bearer abc")));
        assert!(!token_matches("abc", Some("Bearer abd")));
        assert!(!token_matches("abc", None));
        assert_eq!(generate_token().len(), 48);
    }

    #[test]
    fn catalog_classifies_and_token_scope_gates() {
        let catalog = ServerToolCatalog::standard(false, false);
        assert_eq!(
            catalog.get("read_file").unwrap().authority,
            AuthorityLevel::Read
        );
        assert!(!catalog.get("write_file").unwrap().enabled);
        assert!(catalog.report().contains("catalog"));
        let token = ScopedToken::issue(
            "tok-1",
            "s3cret-value",
            TokenScope::read_only(),
            1000,
            Some(3600),
        );
        assert!(token.matches_secret("s3cret-value"));
        assert!(!token.matches_secret("wrong"));
        assert!(catalog.authorize_call("read_file", &token, 2000).is_ok());
        assert!(matches!(
            catalog.authorize_call("write_file", &token, 2000),
            Err(TokenDenyReason::ToolDisabled { .. })
        ));
        // Expired token refused; rotation links lineage, no secret in lines.
        assert!(matches!(
            catalog.authorize_call("read_file", &token, 9999),
            Err(TokenDenyReason::Expired { .. })
        ));
        assert!(token.needs_rotation(9999, 86_400));
        let next = token.rotate("tok-2", "new-secret", 9999, Some(3600));
        assert_eq!(next.rotated_from.as_deref(), Some("tok-1"));
        assert!(!next.line(9999).contains("new-secret"));
        let plan = registration_plan_lines(
            &[RegistrationTarget::Claude, RegistrationTarget::Zed],
            Path::new("/home/u"),
            "termed",
            Path::new("/home/u/proj"),
            Some("http://127.0.0.1:9/mcp"),
            &catalog,
            &next,
            9999,
        );
        let plan = plan.join("\n");
        assert!(plan.contains("tok-2") && !plan.contains("new-secret"));
        assert!(plan.contains("stdio")); // Zed falls back to stdio
    }
}
