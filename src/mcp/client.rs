//! Built-in MCP client: term-ed connects to the MCP servers already
//! configured on the machine (autodiscovered from .mcp.json, Cursor,
//! VS Code, Zed, Claude, Windsurf) instead of only passing them to
//! external agents. Stdio and streamable-HTTP transports, JSON-RPC 2.0,
//! tools/resources/prompts, resource subscriptions, and server-initiated
//! sampling/roots/elicitation requests routed to a host handler. Every
//! tool call passes the AuthorityLattice gate (`mcp::authority`) first.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::core::mcp_hub::{AuthorityLevel, SubscriptionSet, format_resource_context};
use crate::mcp::authority::AuthorityGate;
use crate::mcp::http::{HttpTransport, initialize_params};
use crate::mcp::types::McpTool;

pub const PROTOCOL_VERSION: &str = "2025-03-26";
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);

/// Host answers to server-initiated requests. Sampling and elicitation
/// are approval-gated by the implementor; roots are informational.
pub trait McpHost: Send {
    /// Called before answering a server-initiated request so budget /
    /// approval accounting can attribute it to the right server.
    fn set_current_server(&mut self, _server: &str) {}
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

enum Transport {
    Stdio {
        child: Child,
        stdin: ChildStdin,
        inbox: Receiver<Value>,
    },
    /// `None` only transiently while a request is in flight (borrow dance).
    Http(Option<Box<HttpTransport>>),
}

/// A server notification captured off the wire (resource updates,
/// list-changed, progress, logging…), newest last, capped.
#[derive(Clone, Debug)]
pub struct McpNotification {
    pub method: String,
    pub params: Value,
}

pub struct McpClient {
    pub config: McpServerConfig,
    transport: Transport,
    next_id: u64,
    pub notifications: Vec<McpNotification>,
    pub subscriptions: SubscriptionSet,
    pub resource_templates: Vec<McpResource>,
    /// Raw MCP `annotations` per tool name (authority classification input).
    pub tool_annotations: HashMap<String, Value>,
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
    /// Connect (stdio spawn or streamable HTTP), handshake, and
    /// inventory tools/resources/prompts. A config with both command and
    /// URL prefers stdio (local, no network authority).
    pub fn connect(
        config: McpServerConfig,
        cwd: &Path,
        host: &mut dyn McpHost,
    ) -> Result<Self, String> {
        if config.command.is_empty() {
            let Some(url) = config.url.clone() else {
                return Err(format!("{}: no command or URL configured", config.name));
            };
            let transport = HttpTransport::new(url, &config.env_keys, DEFAULT_TIMEOUT);
            let mut client = Self::bare(config, Transport::Http(Some(Box::new(transport))));
            client.handshake(host)?;
            return Ok(client);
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
        let mut client = Self::bare(
            config,
            Transport::Stdio {
                child,
                stdin,
                inbox,
            },
        );
        client.handshake(host)?;
        Ok(client)
    }

    fn bare(config: McpServerConfig, transport: Transport) -> Self {
        Self {
            config,
            transport,
            next_id: 0,
            notifications: Vec::new(),
            subscriptions: SubscriptionSet::default(),
            resource_templates: Vec::new(),
            tool_annotations: HashMap::new(),
            server_info: Value::Null,
            capabilities: Value::Null,
            tools: Vec::new(),
            resources: Vec::new(),
            prompts: Vec::new(),
            connected_at: Instant::now(),
            last_latency: None,
            calls: 0,
            failures: 0,
        }
    }

    fn handshake(&mut self, host: &mut dyn McpHost) -> Result<(), String> {
        let init = self.request("initialize", initialize_params(), host, DEFAULT_TIMEOUT)?;
        self.server_info = init.get("serverInfo").cloned().unwrap_or(Value::Null);
        self.capabilities = init.get("capabilities").cloned().unwrap_or(Value::Null);
        if let Transport::Http(Some(http)) = &mut self.transport {
            // Subsequent requests carry the negotiated protocol version.
            http.protocol_version = init
                .get("protocolVersion")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| Some(PROTOCOL_VERSION.to_string()));
        }
        self.notify("notifications/initialized", json!({}))?;
        self.refresh_inventory(host)
    }

    pub fn is_http(&self) -> bool {
        matches!(self.transport, Transport::Http(_))
    }

    fn send_stdio(&mut self, value: &Value) -> Result<(), String> {
        let Transport::Stdio { stdin, .. } = &mut self.transport else {
            return Err("send_stdio on HTTP transport".into());
        };
        let line = serde_json::to_string(value).map_err(|e| e.to_string())?;
        writeln!(stdin, "{line}")
            .map_err(|e| format!("{}: write failed: {e}", self.config.name))?;
        stdin
            .flush()
            .map_err(|e| format!("{}: flush failed: {e}", self.config.name))
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        match &mut self.transport {
            Transport::Stdio { .. } => {
                self.send_stdio(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
            }
            Transport::Http(Some(http)) => http
                .notify(method, params)
                .map_err(|e| format!("{}: {e}", self.config.name)),
            Transport::Http(None) => Err("HTTP transport busy".into()),
        }
    }

    fn record_notification(&mut self, msg: &Value) {
        let method = msg
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let uri = params.get("uri").and_then(Value::as_str);
        self.subscriptions.on_notification(&method, uri);
        self.notifications.push(McpNotification { method, params });
        if self.notifications.len() > 256 {
            self.notifications.drain(..64);
        }
    }

    /// Notifications captured since the last drain.
    pub fn drain_notifications(&mut self) -> Vec<McpNotification> {
        std::mem::take(&mut self.notifications)
    }

    /// One JSON-RPC round trip. Server-initiated requests arriving while
    /// waiting are answered through `host`; notifications are recorded
    /// (subscriptions/list-changed tracked) and drainable.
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
        if matches!(self.transport, Transport::Http(_)) {
            // Borrow dance: take the transport out so host callbacks and
            // notification recording can touch `self` freely.
            let Transport::Http(Some(mut http)) =
                std::mem::replace(&mut self.transport, Transport::Http(None))
            else {
                unreachable!()
            };
            let server = self.config.name.clone();
            let mut pending_notifications: Vec<Value> = Vec::new();
            let result = {
                let mut answer = |msg: &Value| {
                    host.set_current_server(&server);
                    Self::server_reply(msg, host)
                };
                let mut on_notification = |msg: &Value| pending_notifications.push(msg.clone());
                http.request(id, method, params, &mut answer, &mut on_notification)
            };
            self.transport = Transport::Http(Some(http));
            for msg in &pending_notifications {
                self.record_notification(msg);
            }
            return match result {
                Ok(value) => {
                    self.last_latency = Some(started.elapsed());
                    self.calls += 1;
                    Ok(value)
                }
                Err(e) => {
                    self.failures += 1;
                    Err(format!("{}: {e}", self.config.name))
                }
            };
        }
        self.send_stdio(&json!({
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
            let Transport::Stdio { inbox, .. } = &self.transport else {
                unreachable!()
            };
            match inbox.recv_timeout(remaining) {
                Ok(msg) => {
                    if msg.get("id").and_then(Value::as_u64) == Some(id)
                        && (msg.get("result").is_some() || msg.get("error").is_some())
                    {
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
                    if let Some(server_method) = msg.get("method").and_then(Value::as_str) {
                        if msg.get("id").is_some() {
                            let _ = server_method;
                            host.set_current_server(&self.config.name.clone());
                            let reply = Self::server_reply(&msg, host);
                            self.send_stdio(&reply)?;
                        } else {
                            self.record_notification(&msg);
                        }
                    }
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

    /// Build the JSON-RPC reply to a server-initiated request (shared by
    /// stdio, which writes it inline, and HTTP, which POSTs it back).
    fn server_reply(msg: &Value, host: &mut dyn McpHost) -> Value {
        let id = msg.get("id").cloned().unwrap_or(Value::Null);
        let method = msg.get("method").and_then(Value::as_str).unwrap_or_default();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let result = match method {
            "sampling/createMessage" => host.sampling(&params),
            "roots/list" => Ok(host.roots()),
            "elicitation/create" => host.elicitation(&params),
            "ping" => Ok(json!({})),
            other => Err(format!("method not supported: {other}")),
        };
        match result {
            Ok(value) => json!({ "jsonrpc": "2.0", "id": id, "result": value }),
            Err(message) => json!({
                "jsonrpc": "2.0", "id": id,
                "error": { "code": -32601, "message": message }
            }),
        }
    }

    pub fn refresh_inventory(&mut self, host: &mut dyn McpHost) -> Result<(), String> {
        if self.capabilities.get("tools").is_some() {
            let listed = self.list_all("tools/list", "tools", host)?;
            self.tool_annotations = listed
                .iter()
                .filter_map(|t| {
                    Some((
                        t.get("name")?.as_str()?.to_string(),
                        t.get("annotations")?.clone(),
                    ))
                })
                .collect();
            self.tools = listed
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
        if self.capabilities.get("resources").is_some() {
            // Templates are optional; failure here is not fatal.
            if let Ok(templates) = self.list_all("resources/templates/list", "resourceTemplates", host) {
                self.resource_templates = templates
                    .iter()
                    .filter_map(|r| {
                        Some(McpResource {
                            uri: r.get("uriTemplate")?.as_str()?.to_string(),
                            name: r.get("name").and_then(Value::as_str).unwrap_or_default().into(),
                            description: r.get("description").and_then(Value::as_str).unwrap_or_default().into(),
                            mime_type: r.get("mimeType").and_then(Value::as_str).unwrap_or_default().into(),
                        })
                    })
                    .collect();
            }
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

    pub fn subscribe_resource(&mut self, uri: &str, host: &mut dyn McpHost) -> Result<(), String> {
        self.request("resources/subscribe", json!({ "uri": uri }), host, DEFAULT_TIMEOUT)?;
        self.subscriptions.subscribe(uri);
        Ok(())
    }

    pub fn unsubscribe_resource(&mut self, uri: &str, host: &mut dyn McpHost) -> Result<(), String> {
        self.request("resources/unsubscribe", json!({ "uri": uri }), host, DEFAULT_TIMEOUT)?;
        self.subscriptions.unsubscribe(uri);
        Ok(())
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
        match &mut self.transport {
            Transport::Stdio { child, .. } => matches!(child.try_wait(), Ok(None)),
            // No cheap liveness probe for HTTP; session state is the signal.
            Transport::Http(_) => true,
        }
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
        match &mut self.transport {
            Transport::Stdio { child, .. } => {
                let _ = child.kill();
                let _ = child.wait();
            }
            Transport::Http(Some(http)) => http.terminate(),
            Transport::Http(None) => {}
        }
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
    /// AuthorityLattice gate: classifies at connect, authorizes per call.
    pub authority: AuthorityGate,
}

impl McpHub {
    /// Connect every autodiscovered server (stdio or streamable HTTP);
    /// failures are recorded, never fatal.
    pub fn connect_discovered(entries: &[Value], cwd: &Path, host: &mut dyn McpHost) -> Self {
        Self::connect_discovered_with_gate(entries, cwd, host, AuthorityGate::default())
    }

    pub fn connect_discovered_with_gate(
        entries: &[Value],
        cwd: &Path,
        host: &mut dyn McpHost,
        authority: AuthorityGate,
    ) -> Self {
        let mut hub = Self {
            clients: Vec::new(),
            errors: Vec::new(),
            routes: HashMap::new(),
            authority,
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
                        hub.authority.register_tool(
                            &config.name,
                            &tool.name,
                            &tool.description,
                            client.tool_annotations.get(&tool.name),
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

    /// Call a tool. Reaching here means the caller's permission prompt
    /// approved this exact call, which satisfies policy approval; the
    /// authority ceiling still applies (Delegate/Payment denied unless
    /// raised). Use [`Self::call_with_policy`] to model unapproved calls.
    pub fn call(
        &mut self,
        namespaced_name: &str,
        arguments: Value,
        host: &mut dyn McpHost,
    ) -> Result<String, String> {
        self.call_with_policy(namespaced_name, arguments, host, true)
    }

    pub fn call_with_policy(
        &mut self,
        namespaced_name: &str,
        arguments: Value,
        host: &mut dyn McpHost,
        policy_approved: bool,
    ) -> Result<String, String> {
        let (index, tool) = self
            .routes
            .get(namespaced_name)
            .cloned()
            .ok_or_else(|| format!("unknown MCP tool {namespaced_name}"))?;
        let server = self.clients[index].config.name.clone();
        self.authority.authorize(&server, &tool, policy_approved)?;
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

    pub fn authority_level(&self, namespaced_name: &str) -> Option<AuthorityLevel> {
        self.authority.level_of(namespaced_name)
    }

    pub fn authority_decisions(&self) -> &[String] {
        self.authority.decision_log()
    }

    fn client_index(&self, server: &str) -> Result<usize, String> {
        self.clients
            .iter()
            .position(|c| c.config.name == server)
            .ok_or_else(|| format!("unknown MCP server {server}"))
    }

    /// `(server, resource)` for every connected server, templates included.
    pub fn all_resources(&self) -> Vec<(&str, &McpResource)> {
        self.clients
            .iter()
            .flat_map(|c| {
                c.resources
                    .iter()
                    .chain(c.resource_templates.iter())
                    .map(move |r| (c.config.name.as_str(), r))
            })
            .collect()
    }

    /// Read a resource and frame it as untrusted context (provenance +
    /// data-not-instruction framing, capped). This is the attach path.
    pub fn read_resource_context(
        &mut self,
        server: &str,
        uri: &str,
        host: &mut dyn McpHost,
        max_chars: usize,
    ) -> Result<String, String> {
        let index = self.client_index(server)?;
        let result = self.clients[index].read_resource(uri, host)?;
        let mut parts = Vec::new();
        if let Some(contents) = result.get("contents").and_then(Value::as_array) {
            for item in contents {
                let mime = item
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .unwrap_or("text/plain");
                if let Some(text) = item.get("text").and_then(Value::as_str) {
                    parts.push(format_resource_context(server, uri, mime, text, max_chars));
                } else if item.get("blob").is_some() {
                    parts.push(format!(
                        "[binary MCP resource {uri} from {server} ({mime}) not attached as text]"
                    ));
                }
            }
        }
        if parts.is_empty() {
            return Err(format!("{server}: resource {uri} returned no contents"));
        }
        Ok(parts.join("\n"))
    }

    pub fn subscribe_resource(
        &mut self,
        server: &str,
        uri: &str,
        host: &mut dyn McpHost,
    ) -> Result<(), String> {
        let index = self.client_index(server)?;
        self.clients[index].subscribe_resource(uri, host)
    }

    /// `(server, prompt)` for every connected server.
    pub fn all_prompts(&self) -> Vec<(&str, &McpPrompt)> {
        self.clients
            .iter()
            .flat_map(|c| c.prompts.iter().map(move |p| (c.config.name.as_str(), p)))
            .collect()
    }

    /// Fetch a prompt and flatten its messages to `role: text` lines,
    /// framed as server-supplied (untrusted) prompt text.
    pub fn get_prompt_text(
        &mut self,
        server: &str,
        name: &str,
        arguments: Value,
        host: &mut dyn McpHost,
    ) -> Result<String, String> {
        let index = self.client_index(server)?;
        let prompt = self.clients[index]
            .prompts
            .iter()
            .find(|p| p.name == name)
            .cloned()
            .ok_or_else(|| format!("{server}: unknown prompt {name}"))?;
        let supplied: Vec<String> = arguments
            .as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default();
        for (arg, _, required) in &prompt.arguments {
            if *required && !supplied.iter().any(|s| s == arg) {
                return Err(format!("{server} prompt {name}: missing required argument {arg}"));
            }
        }
        let result = self.clients[index].get_prompt(name, arguments, host)?;
        let mut lines = vec![format!(
            "[MCP prompt {name} from server {server} — server-supplied text]"
        )];
        if let Some(messages) = result.get("messages").and_then(Value::as_array) {
            for message in messages {
                let role = message.get("role").and_then(Value::as_str).unwrap_or("user");
                let content = message.get("content").cloned().unwrap_or(Value::Null);
                let text = match content.get("type").and_then(Value::as_str) {
                    Some("text") => content
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    Some("resource") => content
                        .pointer("/resource/text")
                        .and_then(Value::as_str)
                        .unwrap_or("[resource]")
                        .to_string(),
                    Some(other) => format!("[{other} content]"),
                    None => String::new(),
                };
                lines.push(format!("{role}: {text}"));
            }
        }
        Ok(lines.join("\n"))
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
    #[test]
    fn http_round_trip_against_own_server() {
        // term-ed as MCP server (loopback HTTP + token) consumed by the
        // streamable-HTTP client: the two halves of this packet meet.
        let dir = std::env::temp_dir().join(format!("term-ed-mcp-http-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("note.txt"), "via http").unwrap();
        let token = crate::mcp::server::generate_token();
        std::env::set_var("TERM_ED_TEST_MCP_TOKEN", &token);
        let executor = Box::new(crate::mcp::server::WorkspaceExecutor::new(dir.clone()));
        let (address, shutdown, handle) =
            crate::mcp::server::spawn_loopback_http(executor, 0, token).unwrap();
        let mut host = NullHost;
        let mut hub = McpHub::connect_discovered(
            &[json!({
                "name": "self",
                "url": format!("http://{address}/mcp"),
                "env_keys": ["TERM_ED_TEST_MCP_TOKEN"]
            })],
            Path::new("."),
            &mut host,
        );
        assert_eq!(hub.clients.len(), 1, "errors: {:?}", hub.errors);
        assert!(hub.clients[0].is_http());
        assert!(hub.is_mcp_tool("self__read_file"));
        let out = hub
            .call("self__read_file", json!({ "path": "note.txt" }), &mut host)
            .unwrap();
        assert_eq!(out, "via http");
        // Authority gate saw and logged the (read) call.
        assert_eq!(
            hub.authority_level("self__read_file"),
            Some(crate::core::mcp_hub::AuthorityLevel::Read)
        );
        assert!(!hub.authority_decisions().is_empty());
        let ctx = hub
            .read_resource_context("self", "term-ed://workspace", &mut host, 4000)
            .unwrap();
        assert!(ctx.contains("Untrusted data"));
        shutdown.store(true, std::sync::atomic::Ordering::Relaxed);
        drop(hub);
        let _ = handle.join();
        std::fs::remove_dir_all(&dir).ok();
    }
}
