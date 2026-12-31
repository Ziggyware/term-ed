//! Built-in MCP client: term-ed connects to the MCP servers already
//! configured on the machine (autodiscovered from .mcp.json, Cursor,
//! VS Code, Zed, Claude, Windsurf) instead of only passing them to
//! external agents. Stdio transport, JSON-RPC 2.0, tools/resources/
//! prompts, and server-initiated sampling/roots/elicitation requests
//! routed to a host handler with approval left to the caller.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::mcp::types::McpTool;

pub const PROTOCOL_VERSION: &str = "2025-03-26";
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);

/// Host answers to server-initiated requests. Sampling and elicitation
/// are approval-gated by the implementor; roots are informational.
pub trait McpHost: Send {
    fn sampling(&mut self, _params: &Value) -> Result<Value, String> {
        Err("sampling not enabled".into())
    }
    fn roots(&mut self) -> Value {
        json!({ "roots": [] })
    }
    fn elicitation(&mut self, _params: &Value) -> Result<Value, String> {
        Err("elicitation not enabled".into())
    }
}

/// No-op host: sampling/elicitation refused, no roots advertised.
pub struct NullHost;
impl McpHost for NullHost {}

#[derive(Clone, Debug)]
pub struct McpServerConfig {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub url: Option<String>,
    /// Env key names to pass through from this process's environment.
    /// Values are never read from config files (autodiscovery drops them).
    pub env_keys: Vec<String>,
}

impl McpServerConfig {
    /// From an autodiscovered entry `{name, command, args, url, env_keys}`.
    pub fn from_discovered(entry: &Value) -> Option<Self> {
        let name = entry.get("name")?.as_str()?.to_string();
        let command = entry
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let url = entry.get("url").and_then(Value::as_str).map(str::to_string);
        if command.is_empty() && url.is_none() {
            return None;
        }
        Some(Self {
            name,
            command,
            args: entry
                .get("args")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            url,
            env_keys: entry
                .get("env_keys")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct McpResource {
    pub uri: String,
    pub name: String,
    pub description: String,
    pub mime_type: String,
}

#[derive(Clone, Debug, Default)]
pub struct McpPrompt {
    pub name: String,
    pub description: String,
    pub arguments: Vec<(String, String, bool)>,
}

pub struct McpClient {
    pub config: McpServerConfig,
    child: Child,
    stdin: ChildStdin,
    inbox: Receiver<Value>,
    next_id: u64,
    pub server_info: Value,
    pub capabilities: Value,
    pub tools: Vec<McpTool>,
    pub resources: Vec<McpResource>,
    pub prompts: Vec<McpPrompt>,
    pub connected_at: Instant,
    pub last_latency: Option<Duration>,
    pub calls: u64,
    pub failures: u64,
}

impl McpClient {
    /// Spawn, handshake, and inventory tools/resources/prompts.
    pub fn connect(
        config: McpServerConfig,
        cwd: &Path,
        host: &mut dyn McpHost,
    ) -> Result<Self, String> {
        if config.command.is_empty() {
            return Err(format!(
                "{}: URL-only MCP servers need the HTTP transport (not yet wired)",
                config.name
            ));
        }
        let mut cmd = Command::new(&config.command);
        cmd.args(&config.args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for key in &config.env_keys {
            if let Ok(value) = std::env::var(key) {
                cmd.env(key, value);
            }
        }
        crate::process_guard::configure(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("{}: could not start {}: {e}", config.name, config.command))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let (tx, inbox): (Sender<Value>, Receiver<Value>) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                if let Ok(value) = serde_json::from_str::<Value>(line)
                    && tx.send(value).is_err()
                {
                    break;
                }
            }
        });
        let mut client = Self {
            config,
            child,
            stdin,
            inbox,
            next_id: 0,
            server_info: Value::Null,
            capabilities: Value::Null,
            tools: Vec::new(),
            resources: Vec::new(),
            prompts: Vec::new(),
            connected_at: Instant::now(),
            last_latency: None,
            calls: 0,
            failures: 0,
        };
        let init = client.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {
                    "sampling": {},
                    "roots": { "listChanged": false },
                    "elicitation": {}
                },
                "clientInfo": { "name": "term-ed", "version": env!("CARGO_PKG_VERSION") }
            }),
            host,
            DEFAULT_TIMEOUT,
        )?;
        client.server_info = init.get("serverInfo").cloned().unwrap_or(Value::Null);
        client.capabilities = init.get("capabilities").cloned().unwrap_or(Value::Null);
        client.notify("notifications/initialized", json!({}))?;
        client.refresh_inventory(host)?;
        Ok(client)
    }

    fn send(&mut self, value: &Value) -> Result<(), String> {
        let line = serde_json::to_string(value).map_err(|e| e.to_string())?;
        writeln!(self.stdin, "{line}")
            .map_err(|e| format!("{}: write failed: {e}", self.config.name))?;
        self.stdin
            .flush()
            .map_err(|e| format!("{}: flush failed: {e}", self.config.name))
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        self.send(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
    }

    /// One JSON-RPC round trip. Server-initiated requests arriving while
    /// waiting are answered through `host`; notifications are dropped
    /// (inventory refresh is explicit).
    pub fn request(
        &mut self,
        method: &str,
        params: Value,
        host: &mut dyn McpHost,
        timeout: Duration,
    ) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        let started = Instant::now();
        self.send(&json!({
            "jsonrpc": "2.0", "id": id, "method": method, "params": params
        }))?;
        let deadline = started + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.failures += 1;
                return Err(format!(
                    "{}: {method} timed out after {}s",
                    self.config.name,
                    timeout.as_secs()
                ));
            }
            match self.inbox.recv_timeout(remaining) {
                Ok(msg) => {
                    if msg.get("id").and_then(Value::as_u64) == Some(id) {
                        self.last_latency = Some(started.elapsed());
                        self.calls += 1;
                        if let Some(error) = msg.get("error") {
                            self.failures += 1;
                            let text = error
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("unknown error");
                            return Err(format!("{}: {method}: {text}", self.config.name));
                        }
                        return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
                    }
                    if let Some(server_method) = msg.get("method").and_then(Value::as_str)
                        && msg.get("id").is_some()
                    {
                        self.answer_server_request(&msg, server_method, host)?;
                    }
                    // Notifications and stray responses: ignore.
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.failures += 1;
                    return Err(format!(
                        "{}: {method} timed out after {}s",
                        self.config.name,
                        timeout.as_secs()
                    ));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.failures += 1;
                    return Err(format!(
                        "{}: server exited during {method}",
                        self.config.name
                    ));
                }
            }
        }
    }

    fn answer_server_request(
        &mut self,
        msg: &Value,
        method: &str,
        host: &mut dyn McpHost,
    ) -> Result<(), String> {
        let id = msg.get("id").cloned().unwrap_or(Value::Null);
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let result = match method {
            "sampling/createMessage" => host.sampling(&params),
            "roots/list" => Ok(host.roots()),
            "elicitation/create" => host.elicitation(&params),
            "ping" => Ok(json!({})),
            other => Err(format!("method not supported: {other}")),
        };
        let reply = match result {
            Ok(value) => json!({ "jsonrpc": "2.0", "id": id, "result": value }),
            Err(message) => json!({
                "jsonrpc": "2.0", "id": id,
                "error": { "code": -32601, "message": message }
            }),
        };
        self.send(&reply)
    }

    pub fn refresh_inventory(&mut self, host: &mut dyn McpHost) -> Result<(), String> {
        if self.capabilities.get("tools").is_some() {
            self.tools = self
                .list_all("tools/list", "tools", host)?
                .iter()
                .filter_map(|t| {
                    Some(McpTool {
                        name: t.get("name")?.as_str()?.to_string(),
                        description: t
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        input_schema: t
                            .get("inputSchema")
                            .cloned()
                            .unwrap_or_else(|| json!({ "type": "object" })),
                    })
                })
                .collect();
        }
        if self.capabilities.get("resources").is_some() {
            self.resources = self
                .list_all("resources/list", "resources", host)?
                .iter()
                .filter_map(|r| {
                    Some(McpResource {
                        uri: r.get("uri")?.as_str()?.to_string(),
                        name: r
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .into(),
                        description: r
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .into(),
                        mime_type: r
                            .get("mimeType")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .into(),
                    })
                })
                .collect();
        }
        if self.capabilities.get("prompts").is_some() {
            self.prompts = self
                .list_all("prompts/list", "prompts", host)?
                .iter()
                .filter_map(|p| {
                    Some(McpPrompt {
                        name: p.get("name")?.as_str()?.to_string(),
                        description: p
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .into(),
                        arguments: p
                            .get("arguments")
                            .and_then(Value::as_array)
                            .map(|args| {
                                args.iter()
                                    .filter_map(|a| {
                                        Some((
                                            a.get("name")?.as_str()?.to_string(),
                                            a.get("description")
                                                .and_then(Value::as_str)
                                                .unwrap_or_default()
                                                .into(),
                                            a.get("required")
                                                .and_then(Value::as_bool)
                                                .unwrap_or(false),
                                        ))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                })
                .collect();
        }
        Ok(())
    }

    fn list_all(
        &mut self,
        method: &str,
        key: &str,
        host: &mut dyn McpHost,
    ) -> Result<Vec<Value>, String> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..64 {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let page = self.request(method, params, host, DEFAULT_TIMEOUT)?;
            if let Some(items) = page.get(key).and_then(Value::as_array) {
                out.extend(items.iter().cloned());
            }
            cursor = page
                .get("nextCursor")
                .and_then(Value::as_str)
                .map(str::to_string);
            if cursor.is_none() {
                break;
            }
        }
        Ok(out)
    }

    pub fn call_tool(
        &mut self,
        name: &str,
        arguments: Value,
        host: &mut dyn McpHost,
    ) -> Result<Value, String> {
        self.request(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
            host,
            DEFAULT_TIMEOUT,
        )
    }

    pub fn read_resource(&mut self, uri: &str, host: &mut dyn McpHost) -> Result<Value, String> {
        self.request(
            "resources/read",
            json!({ "uri": uri }),
            host,
            DEFAULT_TIMEOUT,
        )
    }

    pub fn get_prompt(
        &mut self,
        name: &str,
        arguments: Value,
        host: &mut dyn McpHost,
    ) -> Result<Value, String> {
        self.request(
            "prompts/get",
            json!({ "name": name, "arguments": arguments }),
            host,
            DEFAULT_TIMEOUT,
        )
    }

    pub fn ping(&mut self, host: &mut dyn McpHost) -> Result<Duration, String> {
        let started = Instant::now();
        self.request("ping", json!({}), host, Duration::from_secs(10))?;
        Ok(started.elapsed())
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn status_line(&self) -> String {
        format!(
            "{} · {} tools · {} resources · {} prompts · {} calls · {} failures{}",
            self.config.name,
            self.tools.len(),
            self.resources.len(),
            self.prompts.len(),
            self.calls,
            self.failures,
            self.last_latency
                .map(|d| format!(" · {}ms last", d.as_millis()))
                .unwrap_or_default()
        )
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Flatten a tools/call result into agent-readable text.
pub fn tool_result_text(result: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(content) = result.get("content").and_then(Value::as_array) {
        for block in content {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                        parts.push(text.to_string());
                    }
                }
                Some("resource") => {
                    if let Some(text) = block.pointer("/resource/text").and_then(Value::as_str) {
                        parts.push(text.to_string());
                    } else if let Some(uri) = block.pointer("/resource/uri").and_then(Value::as_str)
                    {
                        parts.push(format!("[resource {uri}]"));
                    }
                }
                Some(other) => parts.push(format!("[{other} content]")),
                None => {}
            }
        }
    }
    if parts.is_empty()
        && let Some(structured) = result.get("structuredContent")
    {
        parts.push(structured.to_string());
    }
    parts.join("\n")
}

/// Every connected server, tools namespaced `server__tool` so the agent
/// surface never collides with built-in tools or other servers.
pub struct McpHub {
    pub clients: Vec<McpClient>,
    pub errors: Vec<String>,
    routes: HashMap<String, (usize, String)>,
}

impl McpHub {
    /// Connect every autodiscovered stdio server; failures are recorded,
    /// never fatal. URL-only servers are reported as pending HTTP.
    pub fn connect_discovered(entries: &[Value], cwd: &Path, host: &mut dyn McpHost) -> Self {
        let mut hub = Self {
            clients: Vec::new(),
            errors: Vec::new(),
            routes: HashMap::new(),
        };
        for entry in entries {
            let Some(config) = McpServerConfig::from_discovered(entry) else {
                continue;
            };
            match McpClient::connect(config.clone(), cwd, host) {
                Ok(client) => {
                    let index = hub.clients.len();
                    for tool in &client.tools {
                        hub.routes.insert(
                            namespaced(&config.name, &tool.name),
                            (index, tool.name.clone()),
                        );
                    }
                    hub.clients.push(client);
                }
                Err(e) => hub.errors.push(e),
            }
        }
        hub
    }

    /// Agent-facing tool definitions for every connected server.
    pub fn agent_tools(&self) -> Vec<McpTool> {
        let mut out = Vec::new();
        for client in &self.clients {
            for tool in &client.tools {
                out.push(McpTool {
                    name: namespaced(&client.config.name, &tool.name),
                    description: format!("[MCP {}] {}", client.config.name, tool.description),
                    input_schema: tool.input_schema.clone(),
                });
            }
        }
        out
    }

    pub fn is_mcp_tool(&self, name: &str) -> bool {
        self.routes.contains_key(name)
    }

    pub fn call(
        &mut self,
        namespaced_name: &str,
        arguments: Value,
        host: &mut dyn McpHost,
    ) -> Result<String, String> {
        let (index, tool) = self
            .routes
            .get(namespaced_name)
            .cloned()
            .ok_or_else(|| format!("unknown MCP tool {namespaced_name}"))?;
        let result = self.clients[index].call_tool(&tool, arguments, host)?;
        let text = tool_result_text(&result);
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            return Err(if text.is_empty() {
                format!("{namespaced_name} failed")
            } else {
                text
            });
        }
        Ok(text)
    }

    pub fn summary(&self) -> String {
        if self.clients.is_empty() && self.errors.is_empty() {
            return "no MCP servers discovered".into();
        }
        let mut lines: Vec<String> = self.clients.iter().map(|c| c.status_line()).collect();
        lines.extend(self.errors.iter().cloned());
        lines.join("\n")
    }
}

pub fn namespaced(server: &str, tool: &str) -> String {
    let clean = |s: &str| {
        s.chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect::<String>()
    };
    format!("{}__{}", clean(server), clean(tool))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovered_entry_parsing() {
        let entry = json!({
            "name": "fs", "command": "npx", "args": ["-y", "server"],
            "env_keys": ["API_KEY"]
        });
        let config = McpServerConfig::from_discovered(&entry).unwrap();
        assert_eq!(config.name, "fs");
        assert_eq!(config.args.len(), 2);
        assert_eq!(config.env_keys, vec!["API_KEY".to_string()]);
        assert!(McpServerConfig::from_discovered(&json!({ "name": "x" })).is_none());
    }

    #[test]
    fn namespacing_and_result_text() {
        assert_eq!(namespaced("my server", "read.file"), "my_server__read_file");
        let result = json!({
            "content": [
                { "type": "text", "text": "hello" },
                { "type": "resource", "resource": { "uri": "file:///x", "text": "body" } }
            ],
            "isError": false
        });
        assert_eq!(tool_result_text(&result), "hello\nbody");
    }

    #[test]
    fn stdio_round_trip_against_fake_server() {
        // Minimal MCP server in Python; skip where no interpreter exists.
        let script = r#"
import sys, json
for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method", "")
    if "id" not in msg:
        continue
    if method == "initialize":
        result = {"protocolVersion": "2025-03-26",
                  "capabilities": {"tools": {}},
                  "serverInfo": {"name": "fake", "version": "1"}}
    elif method == "tools/list":
        result = {"tools": [{"name": "echo", "description": "echo back",
                  "inputSchema": {"type": "object",
                    "properties": {"text": {"type": "string"}}}}]}
    elif method == "tools/call":
        result = {"content": [{"type": "text",
                  "text": msg["params"]["arguments"].get("text", "")}],
                  "isError": False}
    else:
        result = {}
    print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
"#;
        let python = ["python3", "python"]
            .iter()
            .find(|p| crate::plugin::which_program(p).is_some());
        let Some(python) = python else { return };
        let config = McpServerConfig {
            name: "fake".into(),
            command: python.to_string(),
            args: vec!["-c".into(), script.into()],
            url: None,
            env_keys: Vec::new(),
        };
        let mut host = NullHost;
        let mut hub = McpHub::connect_discovered(
            &[json!({
                "name": "fake", "command": python,
                "args": ["-c", script]
            })],
            Path::new("."),
            &mut host,
        );
        assert_eq!(hub.clients.len(), 1, "errors: {:?}", hub.errors);
        assert!(hub.is_mcp_tool("fake__echo"));
        let out = hub
            .call("fake__echo", json!({ "text": "ping" }), &mut host)
            .unwrap();
        assert_eq!(out, "ping");
        let _ = config;
    }
}
