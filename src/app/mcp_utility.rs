//! App-side bridge + input logic for the flagship MCP Utility page.
//!
//! The page state itself is pure shared core
//! (`core::mcp_utility::UtilityState`, rendered by both surfaces); this
//! module owns the side effects: a background thread holding the live
//! `McpHub` (connect / call / read / subscribe / prompt / ping), the
//! request/response channel pair, and every key the page handles.
//! `App::tick` calls [`App::mcp_utility_poll`] each frame while the page
//! is open; key routing sends keys to [`App::mcp_utility_key`] after
//! palette routing.
//!
//! Host honesty: the thread runs a `ProviderHost` with the workspace
//! root advertised and the user's sampling policy installed, but no
//! sampling provider and no approver callback are wired into this
//! thread, so server-initiated sampling is auto-denied and elicitation
//! is declined. `sampling_line`/`status_line` say so on the page.

use super::*;

use std::sync::mpsc::{Receiver, Sender, channel};

use crate::core::mcp_utility::*;
use crate::mcp::client::{McpHub, namespaced};
use crate::mcp::host::ProviderHost;

/// Channel pair to the background thread that owns the live `McpHub`,
/// plus the small bits of bridge-local bookkeeping the core state has
/// no field for (in-flight count, auto-refresh clock, edit backup,
/// live subscriptions). `pub` because `App::mcp_utility_bridge` is a
/// `pub` field; the module itself is private to `crate::app`.
pub struct McpUtilityBridge {
    tx: Sender<UtilityReq>,
    rx: Receiver<UtilityResp>,
    /// Counted requests sent but not yet answered (drives `busy`).
    pending: usize,
    /// Last auto-refresh ping round (see `mcp_utility_auto_refresh_secs`).
    last_auto_ping: Instant,
    /// Field/raw text as it was when editing started (Esc restores it).
    edit_backup: Option<String>,
    /// `(server, uri)` pairs with a live resource subscription.
    subscribed: Vec<(String, String)>,
}

enum UtilityReq {
    Connect {
        entries: Vec<Value>,
        root: PathBuf,
        policy: crate::core::mcp_hub::SamplingPolicy,
    },
    Call {
        server: String,
        tool: String,
        args: Value,
    },
    ReadResource {
        server: String,
        uri: String,
    },
    Subscribe {
        server: String,
        uri: String,
        sub: bool,
    },
    GetPrompt {
        server: String,
        name: String,
        args: Value,
    },
    Ping {
        server: String,
        /// Auto-refresh pings: update latency, don't narrate success.
        quiet: bool,
    },
    Disconnect,
}

enum UtilityResp {
    Snapshot {
        servers: Vec<ServerInfo>,
        tools: Vec<ToolInfo>,
        resources: Vec<ResourceInfo>,
        prompts: Vec<PromptInfo>,
        errors: Vec<String>,
        decisions: Vec<String>,
    },
    CallDone {
        server: String,
        tool: String,
        args_json: String,
        ok: bool,
        duration_ms: u64,
        decision: String,
        decisions: Vec<String>,
        text: String,
    },
    ResourceDone {
        server: String,
        uri: String,
        ok: bool,
        duration_ms: u64,
        text: String,
    },
    SubscribeDone {
        server: String,
        uri: String,
        sub: bool,
        ok: bool,
        duration_ms: u64,
        text: String,
    },
    PromptDone {
        server: String,
        name: String,
        args_json: String,
        ok: bool,
        duration_ms: u64,
        text: String,
    },
    PingDone {
        server: String,
        ok: bool,
        duration_ms: u64,
        quiet: bool,
        error: String,
    },
    Error(String),
}

// ---------- entry / label helpers (shared by UI thread + worker) ----------

fn entry_str(entry: &Value, key: &str) -> String {
    entry
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn entry_args(entry: &Value) -> Vec<String> {
    entry
        .get("args")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn entry_env_keys(entry: &Value) -> Vec<String> {
    entry
        .get("env_keys")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Transport label exactly as the client will use it: a config with
/// both command and URL connects over stdio (see `McpClient::connect`).
fn transport_label(command: &str, args: &[String], url: Option<&str>) -> String {
    if !command.is_empty() {
        format!("stdio · {} {}", command, args.join(" "))
            .trim_end()
            .to_string()
    } else if let Some(url) = url {
        format!("http · {url}")
    } else {
        "unknown".to_string()
    }
}

/// Pretty JSON of the config with env *key names only* — discovery
/// already dropped the values, and they never re-enter here.
fn config_preview(
    name: &str,
    command: &str,
    args: &[String],
    url: Option<&str>,
    env_keys: &[String],
) -> String {
    let mut map = serde_json::Map::new();
    map.insert("name".into(), json!(name));
    if !command.is_empty() {
        map.insert("command".into(), json!(command));
    }
    if !args.is_empty() {
        map.insert("args".into(), json!(args));
    }
    if let Some(url) = url {
        map.insert("url".into(), json!(url));
    }
    if !env_keys.is_empty() {
        map.insert("env_keys".into(), json!(env_keys));
    }
    serde_json::to_string_pretty(&Value::Object(map)).unwrap_or_default()
}

/// A `ServerInfo` from a discovered entry `{name,command,args,url,env_keys}`,
/// before (or without) a live connection.
fn server_from_entry(entry: &Value, status: &str) -> ServerInfo {
    let name = {
        let n = entry_str(entry, "name");
        if n.is_empty() { "mcp".to_string() } else { n }
    };
    let command = entry_str(entry, "command");
    let args = entry_args(entry);
    let url = entry.get("url").and_then(Value::as_str);
    let env_keys = entry_env_keys(entry);
    ServerInfo {
        transport: transport_label(&command, &args, url),
        config_preview: config_preview(&name, &command, &args, url, &env_keys),
        name,
        source: "autodiscovery".to_string(),
        status: status.to_string(),
        enabled: true,
        latency_ms: None,
        error: None,
        tool_count: 0,
        resource_count: 0,
        prompt_count: 0,
        env_keys,
    }
}

/// Candidate MCP config paths, mirroring `autodiscover`'s search order
/// (project first, then per-user), annotated with whether each exists.
fn checked_config_files(root: &Path) -> Vec<String> {
    let mut paths = vec![
        root.join(".mcp.json"),
        root.join(".cursor").join("mcp.json"),
        root.join(".vscode").join("mcp.json"),
        root.join(".zed").join("settings.json"),
    ];
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    if let Some(home) = home {
        let cfg = if cfg!(target_os = "windows") {
            home.join("AppData").join("Roaming")
        } else if cfg!(target_os = "macos") {
            home.join("Library").join("Application Support")
        } else {
            home.join(".config")
        };
        paths.push(home.join(".claude.json"));
        paths.push(home.join(".cursor").join("mcp.json"));
        paths.push(
            home.join(".codeium")
                .join("windsurf")
                .join("mcp_config.json"),
        );
        paths.push(cfg.join("Code").join("User").join("mcp.json"));
        paths.push(cfg.join("Claude").join("claude_desktop_config.json"));
        paths.push(cfg.join("zed").join("settings.json"));
    }
    paths
        .iter()
        .map(|p| {
            format!(
                "{}{}",
                p.display(),
                if p.is_file() { " (found)" } else { "" }
            )
        })
        .collect()
}

/// One-line, length-capped preview for a history record.
fn preview_text(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > 200 {
        let cut: String = flat.chars().take(200).collect();
        format!("{cut}…")
    } else {
        flat
    }
}

/// Prompt-slug sanitisation, identical to the hub view's menu entries
/// (`/mcp:server:prompt` staged in the agent input).
fn slug_part(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_whitespace() || c == ':' {
                '-'
            } else {
                c
            }
        })
        .collect()
}

/// Refuse a call/read/prompt against a server that is toggled off or
/// not actually connected, naming the exact reason.
fn gate_server(state: &UtilityState, server: &str) -> Result<(), String> {
    let Some(info) = state.servers.iter().find(|s| s.name == server) else {
        return Err(format!("unknown MCP server {server} — press r to reconnect"));
    };
    if !info.enabled {
        return Err(format!(
            "{server} is disabled — Enter on the server in the left pane toggles it"
        ));
    }
    if info.status != "connected" {
        let detail = info
            .error
            .as_deref()
            .map(|e| format!(" ({e})"))
            .unwrap_or_default();
        return Err(format!(
            "{server} is {}{detail} — press r to reconnect",
            info.status
        ));
    }
    Ok(())
}

// ---------- background thread: owns the live hub ----------

/// Build the snapshot response from the live clients, plus a `failed`
/// row for every requested entry that did not connect.
fn snapshot_resp(hub: &McpHub, entries: &[Value], host: &ProviderHost) -> UtilityResp {
    let mut servers: Vec<ServerInfo> = Vec::new();
    let mut tools: Vec<ToolInfo> = Vec::new();
    let mut resources: Vec<ResourceInfo> = Vec::new();
    let mut prompts: Vec<PromptInfo> = Vec::new();
    for client in &hub.clients {
        let cfg = &client.config;
        servers.push(ServerInfo {
            name: cfg.name.clone(),
            transport: transport_label(&cfg.command, &cfg.args, cfg.url.as_deref()),
            source: "autodiscovery".to_string(),
            status: "connected".to_string(),
            enabled: true,
            latency_ms: client.last_latency.map(|d| d.as_millis() as u64),
            error: None,
            tool_count: client.tools.len(),
            resource_count: client.resources.len() + client.resource_templates.len(),
            prompt_count: client.prompts.len(),
            env_keys: cfg.env_keys.clone(),
            config_preview: config_preview(
                &cfg.name,
                &cfg.command,
                &cfg.args,
                cfg.url.as_deref(),
                &cfg.env_keys,
            ),
        });
        for tool in &client.tools {
            let authority = hub
                .authority_level(&namespaced(&cfg.name, &tool.name))
                .map(|level| level.label().to_string())
                .unwrap_or_else(|| "unclassified".to_string());
            tools.push(ToolInfo {
                server: cfg.name.clone(),
                name: tool.name.clone(),
                description: tool.description.clone(),
                schema: tool.input_schema.clone(),
                authority,
            });
        }
        for resource in client.resources.iter().chain(client.resource_templates.iter()) {
            resources.push(ResourceInfo {
                server: cfg.name.clone(),
                uri: resource.uri.clone(),
                name: if resource.name.is_empty() {
                    resource.uri.clone()
                } else {
                    resource.name.clone()
                },
                mime: resource.mime_type.clone(),
                description: resource.description.clone(),
            });
        }
        for prompt in &client.prompts {
            prompts.push(PromptInfo {
                server: cfg.name.clone(),
                name: prompt.name.clone(),
                description: prompt.description.clone(),
                args: prompt
                    .arguments
                    .iter()
                    .map(|(name, description, required)| PromptArg {
                        name: name.clone(),
                        required: *required,
                        description: description.clone(),
                    })
                    .collect(),
            });
        }
    }
    for entry in entries {
        let name = entry_str(entry, "name");
        if name.is_empty() || servers.iter().any(|s| s.name == name) {
            continue;
        }
        let mut failed = server_from_entry(entry, "failed");
        failed.error = Some(
            hub.errors
                .iter()
                .find(|e| e.contains(&name))
                .cloned()
                .unwrap_or_else(|| "failed to connect (no detail reported)".to_string()),
        );
        servers.push(failed);
    }
    UtilityResp::Snapshot {
        servers,
        tools,
        resources,
        prompts,
        errors: hub.errors.clone(),
        decisions: {
            let mut decisions = hub.authority_decisions().to_vec();
            decisions.extend(hub.prompt_authority_surface_lines());
            decisions.extend(host.surface_lines());
            decisions
        },
    }
}

/// The worker loop. Never panics on a request error: failures come
/// back as typed responses (or `Error`) and the loop keeps serving.
fn utility_thread(rx: Receiver<UtilityReq>, tx: Sender<UtilityResp>) {
    let mut hub: Option<McpHub> = None;
    // No provider / approver wired: sampling auto-denied, elicitation
    // declined; roots + policy are installed on each Connect.
    let mut host = ProviderHost::default();
    while let Ok(req) = rx.recv() {
        let resp: Option<UtilityResp> = match req {
            UtilityReq::Connect {
                entries,
                root,
                policy,
            } => {
                // Drop the old hub first so old stdio servers die
                // before their replacements spawn.
                hub = None;
                host = ProviderHost::default()
                    .with_roots(&[root.as_path()])
                    .unwrap_or_default();
                host.policy = policy;
                let connected = McpHub::connect_discovered(&entries, &root, &mut host);
                let resp = snapshot_resp(&connected, &entries, &host);
                hub = Some(connected);
                Some(resp)
            }
            UtilityReq::Call { server, tool, args } => {
                let started = Instant::now();
                let args_json = serde_json::to_string(&args).unwrap_or_default();
                let (ok, text, decision, decisions) = match hub.as_mut() {
                    None => (
                        false,
                        "not connected — press r to reconnect".to_string(),
                        "not attempted (no live hub)".to_string(),
                        Vec::new(),
                    ),
                    Some(hub) => {
                        let ns = namespaced(&server, &tool);
                        let level = hub
                            .authority_level(&ns)
                            .map(|l| l.label().to_string())
                            .unwrap_or_else(|| "unclassified".to_string());
                        // `hub.call` = policy-approved: the user pressed
                        // run on this exact test call. The authority
                        // ceiling still applies inside the gate.
                        let decision = format!("{level} · approved by user test call");
                        match hub.call(&ns, args, &mut host) {
                            Ok(text) => {
                                (true, text, decision, hub.authority_decisions().to_vec())
                            }
                            Err(e) => {
                                (false, e, decision, hub.authority_decisions().to_vec())
                            }
                        }
                    }
                };
                Some(UtilityResp::CallDone {
                    server,
                    tool,
                    args_json,
                    ok,
                    duration_ms: started.elapsed().as_millis() as u64,
                    decision,
                    decisions,
                    text,
                })
            }
            UtilityReq::ReadResource { server, uri } => {
                let started = Instant::now();
                let (ok, text) = match hub.as_mut() {
                    None => (false, "not connected — press r to reconnect".to_string()),
                    Some(hub) => {
                        match hub.read_resource_context(&server, &uri, &mut host, 32_000) {
                            Ok(text) => (true, text),
                            Err(e) => (false, e),
                        }
                    }
                };
                Some(UtilityResp::ResourceDone {
                    server,
                    uri,
                    ok,
                    duration_ms: started.elapsed().as_millis() as u64,
                    text,
                })
            }
            UtilityReq::Subscribe { server, uri, sub } => {
                let started = Instant::now();
                let (ok, text) = match hub.as_mut() {
                    None => (false, "not connected — press r to reconnect".to_string()),
                    Some(hub) => match hub
                        .clients
                        .iter_mut()
                        .find(|c| c.config.name == server)
                    {
                        None => (false, format!("unknown MCP server {server}")),
                        Some(client) => {
                            let result = if sub {
                                client.subscribe_resource(&uri, &mut host)
                            } else {
                                client.unsubscribe_resource(&uri, &mut host)
                            };
                            match result {
                                Ok(()) => (
                                    true,
                                    format!(
                                        "{} {uri} on {server}",
                                        if sub { "subscribed to" } else { "unsubscribed from" }
                                    ),
                                ),
                                Err(e) => (false, e),
                            }
                        }
                    },
                };
                Some(UtilityResp::SubscribeDone {
                    server,
                    uri,
                    sub,
                    ok,
                    duration_ms: started.elapsed().as_millis() as u64,
                    text,
                })
            }
            UtilityReq::GetPrompt { server, name, args } => {
                let started = Instant::now();
                let args_json = serde_json::to_string(&args).unwrap_or_default();
                let (ok, text) = match hub.as_mut() {
                    None => (false, "not connected — press r to reconnect".to_string()),
                    Some(hub) => match hub.get_prompt_text(&server, &name, args, &mut host) {
                        Ok(text) => (true, text),
                        Err(e) => (false, e),
                    },
                };
                Some(UtilityResp::PromptDone {
                    server,
                    name,
                    args_json,
                    ok,
                    duration_ms: started.elapsed().as_millis() as u64,
                    text,
                })
            }
            UtilityReq::Ping { server, quiet } => {
                let started = Instant::now();
                let (ok, error) = match hub.as_mut() {
                    None => (false, "not connected — press r to reconnect".to_string()),
                    Some(hub) => match hub
                        .clients
                        .iter_mut()
                        .find(|c| c.config.name == server)
                    {
                        None => (false, format!("unknown MCP server {server}")),
                        Some(client) => match client.ping(&mut host) {
                            Ok(latency) => {
                                client.last_latency = Some(latency);
                                (true, String::new())
                            }
                            Err(e) => (false, e),
                        },
                    },
                };
                Some(UtilityResp::PingDone {
                    server,
                    ok,
                    duration_ms: started.elapsed().as_millis() as u64,
                    quiet,
                    error,
                })
            }
            UtilityReq::Disconnect => {
                hub = None;
                host = ProviderHost::default();
                None
            }
        };
        if let Some(resp) = resp
            && tx.send(resp).is_err()
        {
            break;
        }
    }
    // Channel closed (page closed / app exiting): dropping the hub
    // kills stdio children and terminates HTTP sessions.
    drop(hub);
}

// ---------- App side ----------

impl App {
    /// Open the MCP Utility page: seed state from discovery (useful
    /// before the connect finishes), spawn the bridge thread, and
    /// kick off a connect.
    pub(in crate::app) fn mcp_utility_open(&mut self) {
        if self.mcp_utility.is_some() {
            return;
        }
        // Sync enable/disable choices from the hub view model.
        self.mcp_hub_refresh();
        let root = self.explorer.root.clone();
        let mut state = UtilityState::default();
        let density = self.preferences.editor.mcp_utility_density.clone();
        state.density = if density.is_empty() {
            "comfortable".to_string()
        } else {
            density
        };
        state.saved = load_saved_tests(&root);
        self.mcp_utility_spawn();
        self.mcp_utility_start_connect(&mut state);
        self.mcp_utility = Some(state);
    }

    /// Close the page and disconnect the live hub.
    pub(in crate::app) fn mcp_utility_close(&mut self) {
        self.mcp_utility = None;
        self.mcp_utility_teardown();
    }

    fn mcp_utility_teardown(&mut self) {
        if let Some(bridge) = self.mcp_utility_bridge.as_ref() {
            let _ = bridge.tx.send(UtilityReq::Disconnect);
        }
        // Dropping the bridge closes the request channel; the thread
        // exits after the Disconnect and drops the hub.
        self.mcp_utility_bridge = None;
    }

    fn mcp_utility_spawn(&mut self) {
        let (tx_req, rx_req) = channel::<UtilityReq>();
        let (tx_resp, rx_resp) = channel::<UtilityResp>();
        std::thread::spawn(move || utility_thread(rx_req, tx_resp));
        self.mcp_utility_bridge = Some(McpUtilityBridge {
            tx: tx_req,
            rx: rx_resp,
            pending: 0,
            last_auto_ping: Instant::now(),
            edit_backup: None,
            subscribed: Vec::new(),
        });
    }

    /// Send a request; `counted` requests drive the `busy` flag until
    /// their response lands in `mcp_utility_poll`.
    fn mcp_utility_send(&mut self, req: UtilityReq, counted: bool) -> bool {
        let Some(bridge) = self.mcp_utility_bridge.as_mut() else {
            return false;
        };
        if bridge.tx.send(req).is_err() {
            return false;
        }
        if counted {
            bridge.pending += 1;
        }
        true
    }

    /// (Re)discover servers, seed the server rail immediately, and
    /// send Connect to the worker. Shared by open and `r` reconnect.
    fn mcp_utility_start_connect(&mut self, state: &mut UtilityState) {
        let root = self.explorer.root.clone();
        state.checked_files = checked_config_files(&root);
        state.sampling_line = format!(
            "{} · utility host: sampling auto-denied (no provider/approver wired), \
             elicitation declined, workspace root advertised",
            self.mcp_sampling.summary_line()
        );
        // Fresh discovery (not the session cache) so config edits made
        // via `o` show up on reconnect.
        let entries = crate::autodiscover::discover(&root).mcp_servers;
        let old_enabled: Vec<(String, bool)> = state
            .servers
            .iter()
            .map(|s| (s.name.clone(), s.enabled))
            .collect();
        state.servers = entries
            .iter()
            .map(|entry| {
                let mut info = server_from_entry(entry, "connecting");
                if let Some((_, enabled)) = old_enabled.iter().find(|(n, _)| *n == info.name) {
                    info.enabled = *enabled;
                } else if let Some(view) = self.mcp_hub_view.server(&info.name) {
                    info.enabled = view.enabled;
                }
                info
            })
            .collect();
        state.tools.clear();
        state.resources.clear();
        state.prompts.clear();
        state.item_sel = 0;
        state.clamp();
        state.rebuild_form();
        if entries.is_empty() {
            // Nothing to connect to: drop any live hub from a previous
            // connect so stale servers/subscriptions do not linger.
            let _ = self.mcp_utility_send(UtilityReq::Disconnect, false);
            state.connecting = false;
            state.busy = false;
            state.tab = UtilityTab::Config;
            state.status_line = if std::env::var_os("TERMED_NO_AUTODISCOVER").is_some() {
                "Discovery disabled by TERMED_NO_AUTODISCOVER — unset it and press r".to_string()
            } else {
                "No MCP servers discovered — add .mcp.json (Config tab: template + checked paths), then r"
                    .to_string()
            };
            state.result_title = "No MCP servers discovered".to_string();
            state.result_text = template_config().to_string();
            state.result_scroll = 0;
            return;
        }
        state.connecting = true;
        state.status_line = format!(
            "Connecting to {} MCP server(s)… · sampling auto-denied in utility host",
            entries.len()
        );
        let req = UtilityReq::Connect {
            entries: entries.clone(),
            root: root.clone(),
            policy: self.mcp_sampling.clone(),
        };
        if self.mcp_utility_bridge.is_none() {
            self.mcp_utility_spawn();
        }
        if !self.mcp_utility_send(req, false) {
            // Worker died (should not happen): respawn once and retry.
            self.mcp_utility_spawn();
            let retry = UtilityReq::Connect {
                entries,
                root,
                policy: self.mcp_sampling.clone(),
            };
            if !self.mcp_utility_send(retry, false) {
                state.connecting = false;
                state.status_line =
                    "MCP utility worker unavailable — Esc to close and reopen the page"
                        .to_string();
            }
        }
    }

    /// Drain worker responses (non-blocking) and apply them to the
    /// page state. Called from `App::tick` every frame while open;
    /// also runs the auto-refresh ping round when configured.
    pub(in crate::app) fn mcp_utility_poll(&mut self) {
        if self.mcp_utility.is_none() {
            return;
        }
        let cap = self.preferences.editor.mcp_utility_history_cap;
        let auto_secs = self.preferences.editor.mcp_utility_auto_refresh_secs;
        // Auto-refresh candidates, read before borrowing the bridge.
        let (connecting, ping_targets) = match self.mcp_utility.as_ref() {
            Some(state) => (
                state.connecting,
                state
                    .servers
                    .iter()
                    .filter(|s| s.enabled && s.status == "connected")
                    .map(|s| s.name.clone())
                    .collect::<Vec<_>>(),
            ),
            None => return,
        };
        let mut responses: Vec<UtilityResp> = Vec::new();
        let mut pending_after = 0usize;
        if let Some(bridge) = self.mcp_utility_bridge.as_mut() {
            while let Ok(resp) = bridge.rx.try_recv() {
                let counted = match &resp {
                    UtilityResp::CallDone { .. }
                    | UtilityResp::ResourceDone { .. }
                    | UtilityResp::SubscribeDone { .. }
                    | UtilityResp::PromptDone { .. } => true,
                    UtilityResp::PingDone { quiet, .. } => !quiet,
                    UtilityResp::Snapshot { .. } | UtilityResp::Error(_) => false,
                };
                if counted {
                    bridge.pending = bridge.pending.saturating_sub(1);
                }
                responses.push(resp);
            }
            if auto_secs > 0
                && !connecting
                && bridge.pending == 0
                && bridge.last_auto_ping.elapsed() >= Duration::from_secs(auto_secs)
            {
                bridge.last_auto_ping = Instant::now();
                for server in ping_targets {
                    let _ = bridge.tx.send(UtilityReq::Ping {
                        server,
                        quiet: true,
                    });
                }
            }
            pending_after = bridge.pending;
        }
        if responses.is_empty() {
            if let Some(state) = self.mcp_utility.as_mut() {
                state.busy = pending_after > 0;
            }
            return;
        }
        let mut toasts: Vec<(String, ToastKind)> = Vec::new();
        let mut stage_in_agent: Option<String> = None;
        let mut subscription_updates: Vec<(String, String, bool)> = Vec::new();
        if let Some(state) = self.mcp_utility.as_mut() {
            for resp in responses {
                match resp {
                    UtilityResp::Snapshot {
                        servers,
                        tools,
                        resources,
                        prompts,
                        errors,
                        decisions,
                    } => {
                        // Preserve the user's enable toggles and last
                        // known latency across the snapshot replace.
                        let old: Vec<(String, bool, Option<u64>)> = state
                            .servers
                            .iter()
                            .map(|s| (s.name.clone(), s.enabled, s.latency_ms))
                            .collect();
                        state.servers = servers;
                        for server in &mut state.servers {
                            if let Some((_, enabled, latency)) =
                                old.iter().find(|(n, _, _)| *n == server.name)
                            {
                                server.enabled = *enabled;
                                if server.latency_ms.is_none() {
                                    server.latency_ms = *latency;
                                }
                            }
                        }
                        state.tools = tools;
                        state.resources = resources;
                        state.prompts = prompts;
                        state.decisions = decisions;
                        state.connecting = false;
                        state.clamp();
                        state.rebuild_form();
                        let up = state
                            .servers
                            .iter()
                            .filter(|s| s.status == "connected")
                            .count();
                        state.status_line = format!(
                            "Connected: {up}/{} server(s) · {} tool(s) · {} resource(s) · {} prompt(s){}",
                            state.servers.len(),
                            state.tools.len(),
                            state.resources.len(),
                            state.prompts.len(),
                            if errors.is_empty() {
                                String::new()
                            } else {
                                format!(" · {} error(s): {}", errors.len(), errors[0])
                            }
                        );
                        if !errors.is_empty() {
                            state.result_title = "Connection errors".to_string();
                            state.result_text = errors.join("\n");
                            state.result_scroll = 0;
                        }
                    }
                    UtilityResp::CallDone {
                        server,
                        tool,
                        args_json,
                        ok,
                        duration_ms,
                        decision,
                        decisions,
                        text,
                    } => {
                        if !decisions.is_empty() {
                            state.decisions = decisions;
                        }
                        state.push_history(
                            CallRecord {
                                when: utc_timestamp_now(),
                                server: server.clone(),
                                tool: tool.clone(),
                                args_json: args_json.clone(),
                                ok,
                                duration_ms,
                                decision: decision.clone(),
                                result_preview: preview_text(&text),
                            },
                            cap,
                        );
                        if state.result_title.starts_with("Batch:") {
                            // Batch run: append each result under its args.
                            if !state.result_text.is_empty() {
                                state.result_text.push_str("\n\n");
                            }
                            state.result_text.push_str(&format!(
                                "--- {args_json} → {} ({duration_ms}ms)\n{}",
                                if ok { "OK" } else { "ERR" },
                                pretty_json(&text)
                            ));
                            state.status_line = format!(
                                "Batch {server}__{tool}: {} in {duration_ms}ms ({decision})",
                                if ok { "OK" } else { "ERR" }
                            );
                        } else {
                            state.result_title = format!("{server}__{tool}");
                            state.result_text = pretty_json(&text);
                            state.result_scroll = 0;
                            state.status_line = format!(
                                "{server}__{tool} {} in {duration_ms}ms ({decision})",
                                if ok { "OK" } else { "failed" }
                            );
                        }
                    }
                    UtilityResp::ResourceDone {
                        server,
                        uri,
                        ok,
                        duration_ms,
                        text,
                    } => {
                        state.push_history(
                            CallRecord {
                                when: utc_timestamp_now(),
                                server: server.clone(),
                                tool: format!("resources/read {uri}"),
                                args_json: json!({ "uri": uri }).to_string(),
                                ok,
                                duration_ms,
                                decision: "read · user-requested".to_string(),
                                result_preview: preview_text(&text),
                            },
                            cap,
                        );
                        state.result_title = format!("{server}:{uri}");
                        state.result_text = pretty_json(&text);
                        state.result_scroll = 0;
                        state.status_line = format!(
                            "Resource {uri} {} in {duration_ms}ms",
                            if ok { "read" } else { "failed" }
                        );
                    }
                    UtilityResp::SubscribeDone {
                        server,
                        uri,
                        sub,
                        ok,
                        duration_ms,
                        text,
                    } => {
                        if ok {
                            subscription_updates.push((server.clone(), uri.clone(), sub));
                        }
                        state.status_line = if ok {
                            format!("{text} ({duration_ms}ms) — u toggles")
                        } else {
                            format!("Subscription failed for {uri} on {server}: {text}")
                        };
                    }
                    UtilityResp::PromptDone {
                        server,
                        name,
                        args_json,
                        ok,
                        duration_ms,
                        text,
                    } => {
                        state.push_history(
                            CallRecord {
                                when: utc_timestamp_now(),
                                server: server.clone(),
                                tool: format!("prompts/get {name}"),
                                args_json,
                                ok,
                                duration_ms,
                                decision: "read · user-requested".to_string(),
                                result_preview: preview_text(&text),
                            },
                            cap,
                        );
                        state.result_title = format!("Prompt {server}:{name}");
                        state.result_text = text.clone();
                        state.result_scroll = 0;
                        if ok {
                            // Get + stage: the fetched prompt lands in
                            // the agent input for review before sending.
                            stage_in_agent = Some(text);
                            state.status_line = format!(
                                "Prompt {name} fetched in {duration_ms}ms and staged in agent input — Esc to review/send"
                            );
                        } else {
                            state.status_line =
                                format!("Prompt {name} failed in {duration_ms}ms: see result");
                        }
                    }
                    UtilityResp::PingDone {
                        server,
                        ok,
                        duration_ms,
                        quiet,
                        error,
                    } => {
                        if let Some(info) =
                            state.servers.iter_mut().find(|s| s.name == server)
                        {
                            if ok {
                                info.latency_ms = Some(duration_ms);
                                info.error = None;
                            } else {
                                info.error = Some(error.clone());
                            }
                        }
                        if ok {
                            if !quiet {
                                state.status_line =
                                    format!("{server} ping OK · {duration_ms}ms");
                            }
                        } else {
                            state.status_line =
                                format!("{server} ping failed: {error} — r reconnects");
                        }
                    }
                    UtilityResp::Error(message) => {
                        state.connecting = false;
                        state.status_line = message.clone();
                        toasts.push((message, ToastKind::Error));
                    }
                }
            }
            state.busy = pending_after > 0;
            state.clamp();
        }
        if let Some(bridge) = self.mcp_utility_bridge.as_mut() {
            for (server, uri, sub) in subscription_updates {
                bridge
                    .subscribed
                    .retain(|(s, u)| !(s == &server && u == &uri));
                if sub {
                    bridge.subscribed.push((server, uri));
                }
            }
        }
        if let Some(text) = stage_in_agent {
            if !self.agent.input.is_empty() && !self.agent.input.ends_with(char::is_whitespace) {
                self.agent.input.push('\n');
            }
            self.agent.input.push_str(&text);
            self.agent.cursor = self.agent.input.chars().count();
        }
        for (text, kind) in toasts {
            self.toast(text, kind);
        }
    }

    // ---------- key handling ----------

    /// Every key while the page is open. Search/edit modes capture
    /// characters first; Esc exits the mode before it closes the page.
    pub(in crate::app) fn mcp_utility_key(&mut self, code: KeyCode, ctrl: bool, alt: bool) {
        let Some(mut state) = self.mcp_utility.take() else {
            return;
        };
        let mut keep = true;

        if state.searching {
            match code {
                KeyCode::Esc | KeyCode::Enter => {
                    state.searching = false;
                    state.clamp();
                    state.rebuild_form();
                    state.status_line = if state.search.is_empty() {
                        "Search cleared".to_string()
                    } else {
                        format!("Filter: {:?} ({} item(s))", state.search, state.item_count())
                    };
                }
                KeyCode::Backspace => {
                    state.search.pop();
                    state.item_sel = 0;
                    state.clamp();
                }
                KeyCode::Char(c) if !ctrl && !alt => {
                    state.search.push(c);
                    state.item_sel = 0;
                    state.clamp();
                }
                _ => {}
            }
            self.mcp_utility = Some(state);
            return;
        }

        if state.editing {
            match code {
                KeyCode::Esc => {
                    // Cancel: restore the value editing started from.
                    if let Some(bridge) = self.mcp_utility_bridge.as_mut()
                        && let Some(backup) = bridge.edit_backup.take()
                    {
                        if state.raw_json {
                            state.raw_text = backup;
                        } else if let Some(field) = state.form.get_mut(state.form_sel) {
                            field.value = backup;
                        }
                    }
                    state.editing = false;
                    state.status_line = "Edit cancelled".to_string();
                }
                KeyCode::Enter => {
                    state.editing = false;
                    if let Some(bridge) = self.mcp_utility_bridge.as_mut() {
                        bridge.edit_backup = None;
                    }
                    state.status_line = match state.current_args() {
                        Ok(_) => "Arguments ready — Ctrl+R to run".to_string(),
                        Err(e) => format!("Arguments incomplete: {e}"),
                    };
                }
                KeyCode::Backspace | KeyCode::Delete => {
                    if state.raw_json {
                        state.raw_text.pop();
                    } else if let Some(field) = state.form.get_mut(state.form_sel) {
                        field.value.pop();
                    }
                }
                KeyCode::F(5) => {
                    state.editing = false;
                    self.mcp_utility_run(&mut state);
                }
                KeyCode::Char('r') if ctrl => {
                    state.editing = false;
                    self.mcp_utility_run(&mut state);
                }
                KeyCode::Char(c) if !ctrl && !alt => {
                    if state.raw_json {
                        state.raw_text.push(c);
                    } else if let Some(field) = state.form.get_mut(state.form_sel) {
                        field.value.push(c);
                    }
                }
                _ => {}
            }
            self.mcp_utility = Some(state);
            return;
        }

        match code {
            KeyCode::Esc => {
                keep = false;
                self.mcp_utility_teardown();
            }
            KeyCode::Tab => {
                state.focus = match state.focus {
                    UtilityFocus::Servers => UtilityFocus::Items,
                    UtilityFocus::Items => UtilityFocus::Detail,
                    UtilityFocus::Detail => UtilityFocus::Servers,
                };
            }
            KeyCode::BackTab => {
                state.focus = match state.focus {
                    UtilityFocus::Servers => UtilityFocus::Detail,
                    UtilityFocus::Detail => UtilityFocus::Items,
                    UtilityFocus::Items => UtilityFocus::Servers,
                };
            }
            KeyCode::Left => self.mcp_utility_left_right(&mut state, -1),
            KeyCode::Right => self.mcp_utility_left_right(&mut state, 1),
            KeyCode::Up => Self::mcp_utility_move(&mut state, -1),
            KeyCode::Down => Self::mcp_utility_move(&mut state, 1),
            KeyCode::Home => Self::mcp_utility_jump(&mut state, false),
            KeyCode::End => Self::mcp_utility_jump(&mut state, true),
            KeyCode::PageUp => {
                state.result_scroll = state.result_scroll.saturating_sub(10);
            }
            KeyCode::PageDown => {
                state.result_scroll = state.result_scroll.saturating_add(10);
                state.clamp();
            }
            KeyCode::Enter => self.mcp_utility_enter(&mut state),
            KeyCode::F(5) => self.mcp_utility_run(&mut state),
            KeyCode::Char(c) => {
                if ctrl {
                    if c == 'r' {
                        self.mcp_utility_run(&mut state);
                    }
                } else if !alt {
                    match c {
                        '[' => {
                            let tab = state.tab.next().next().next().next();
                            Self::mcp_utility_set_tab(&mut state, tab)
                        }
                        ']' => {
                            let tab = state.tab.next();
                            Self::mcp_utility_set_tab(&mut state, tab)
                        }
                        '/' => {
                            state.searching = true;
                            state.status_line =
                                "Search: type to filter · Enter keep · Esc done".to_string();
                        }
                        'e' => self.mcp_utility_begin_edit(&mut state),
                        'r' => self.mcp_utility_start_connect(&mut state),
                        'p' => self.mcp_utility_ping(&mut state),
                        's' => self.mcp_utility_save_test(&mut state),
                        'b' => self.mcp_utility_batch(&mut state),
                        'u' => self.mcp_utility_subscribe(&mut state),
                        'y' => {
                            if state.result_text.is_empty() {
                                state.status_line =
                                    "Nothing to copy — run a tool/read a resource first"
                                        .to_string();
                            } else {
                                self.clipboard.set(state.result_text.clone(), false);
                                state.status_line = "Result copied to clipboard".to_string();
                                self.toast("MCP result copied", ToastKind::Success);
                            }
                        }
                        'j' => {
                            state.raw_json = !state.raw_json;
                            if state.raw_json {
                                // Seed from the current form arguments.
                                match state.current_args() {
                                    Ok(args) => {
                                        state.raw_text =
                                            serde_json::to_string_pretty(&args)
                                                .unwrap_or_else(|_| "{}".to_string());
                                        state.status_line =
                                            "Raw JSON arguments — e edit · j back to form"
                                                .to_string();
                                    }
                                    Err(e) => {
                                        state.status_line = format!(
                                            "Raw JSON (form incomplete: {e}) — e edit · j back to form"
                                        );
                                    }
                                }
                            } else {
                                state.status_line =
                                    "Form arguments (raw edits are not applied back)".to_string();
                            }
                        }
                        'o' => keep = self.mcp_utility_open_config(&mut state),
                        'i' => keep = self.mcp_utility_insert_mention(&mut state),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        if keep {
            self.mcp_utility = Some(state);
        }
    }

    fn mcp_utility_set_tab(state: &mut UtilityState, tab: UtilityTab) {
        state.tab = tab;
        state.item_sel = 0;
        state.clamp();
        state.rebuild_form();
        state.status_line = format!("{} tab", tab.label());
    }

    /// Left/Right: cycle the selected field's enum values in the
    /// Detail pane when it has any; otherwise cycle tabs.
    fn mcp_utility_left_right(&mut self, state: &mut UtilityState, delta: isize) {
        let enum_field = if state.focus == UtilityFocus::Detail && !state.raw_json {
            state
                .form
                .get(state.form_sel)
                .filter(|f| !f.enum_values.is_empty())
                .map(|f| (f.enum_values.clone(), f.value.clone()))
        } else {
            None
        };
        if let Some((values, value)) = enum_field {
            let current = values.iter().position(|v| *v == value);
            let next = match current {
                Some(i) => (i as isize + delta).rem_euclid(values.len() as isize) as usize,
                None => 0,
            };
            if let Some(field) = state.form.get_mut(state.form_sel) {
                field.value = values[next].clone();
                state.status_line = format!("{} = {}", field.name, field.value);
            }
            return;
        }
        let tab = if delta > 0 {
            state.tab.next()
        } else {
            state.tab.next().next().next().next()
        };
        Self::mcp_utility_set_tab(state, tab);
    }

    fn mcp_utility_move(state: &mut UtilityState, delta: isize) {
        let shift = |sel: usize, count: usize| -> usize {
            if count == 0 {
                0
            } else {
                (sel as isize + delta).clamp(0, count as isize - 1) as usize
            }
        };
        match state.focus {
            UtilityFocus::Servers => {
                state.server_sel = shift(state.server_sel, state.servers.len());
                state.item_sel = 0;
                state.clamp();
                state.rebuild_form();
            }
            UtilityFocus::Items => {
                state.item_sel = shift(state.item_sel, state.item_count());
                state.clamp();
                if matches!(
                    state.tab,
                    UtilityTab::Tools | UtilityTab::Resources | UtilityTab::Prompts
                ) {
                    state.rebuild_form();
                }
            }
            UtilityFocus::Detail => {
                if state.form.is_empty() {
                    state.result_scroll = shift(
                        state.result_scroll,
                        state.result_text.lines().count(),
                    );
                } else {
                    state.form_sel = shift(state.form_sel, state.form.len());
                }
            }
        }
    }

    fn mcp_utility_jump(state: &mut UtilityState, last: bool) {
        match state.focus {
            UtilityFocus::Servers => {
                state.server_sel = if last {
                    state.servers.len().saturating_sub(1)
                } else {
                    0
                };
                state.item_sel = 0;
                state.clamp();
                state.rebuild_form();
            }
            UtilityFocus::Items => {
                state.item_sel = if last {
                    state.item_count().saturating_sub(1)
                } else {
                    0
                };
                state.clamp();
                state.rebuild_form();
            }
            UtilityFocus::Detail => {
                state.form_sel = if last {
                    state.form.len().saturating_sub(1)
                } else {
                    0
                };
            }
        }
    }

    fn mcp_utility_enter(&mut self, state: &mut UtilityState) {
        match state.focus {
            UtilityFocus::Servers => {
                let Some(server) = state.servers.get_mut(state.server_sel) else {
                    state.status_line =
                        "No MCP servers — Config tab shows where to add one".to_string();
                    return;
                };
                server.enabled = !server.enabled;
                let (name, enabled) = (server.name.clone(), server.enabled);
                // Keep the hub view model in step (agent surface gate).
                if let Some(view) = self
                    .mcp_hub_view
                    .servers
                    .iter_mut()
                    .find(|s| s.name == name)
                {
                    view.enabled = enabled;
                }
                state.status_line = format!(
                    "{name} {}",
                    if enabled {
                        "enabled"
                    } else {
                        "disabled — its tools/resources/prompts are refused here"
                    }
                );
            }
            UtilityFocus::Items => {
                state.focus = UtilityFocus::Detail;
                state.rebuild_form();
                state.status_line = match state.tab {
                    UtilityTab::Tools => state
                        .selected_tool()
                        .map(|t| {
                            format!(
                                "{}__{} · authority {} · e edit args · Ctrl+R run",
                                t.server, t.name, t.authority
                            )
                        })
                        .unwrap_or_else(|| "No tool selected".to_string()),
                    UtilityTab::Resources => state
                        .selected_resource()
                        .map(|r| format!("{} · Ctrl+R read · u subscribe · i mention", r.uri))
                        .unwrap_or_else(|| "No resource selected".to_string()),
                    UtilityTab::Prompts => state
                        .selected_prompt()
                        .map(|p| {
                            format!(
                                "{}:{} · e edit args · Ctrl+R fetch+stage",
                                p.server, p.name
                            )
                        })
                        .unwrap_or_else(|| "No prompt selected".to_string()),
                    UtilityTab::Log => {
                        if let Some(rec) = state.history.get(state.item_sel).cloned() {
                            state.result_title = format!("{}/{}", rec.server, rec.tool);
                            state.result_text = format!(
                                "{}\nargs: {}\ndecision: {}",
                                rec.line(),
                                pretty_json(&rec.args_json),
                                rec.decision
                            );
                            state.result_scroll = 0;
                            "Log entry in result pane".to_string()
                        } else {
                            "No calls yet — Ctrl+R on a tool lands here".to_string()
                        }
                    }
                    UtilityTab::Config => {
                        if let Some(server) = state.servers.get(state.item_sel).cloned() {
                            state.result_title = format!("Config · {}", server.name);
                            state.result_text = server.config_preview.clone();
                            state.result_scroll = 0;
                            format!("{} · o opens the config file", server.name)
                        } else {
                            "No servers configured — template below".to_string()
                        }
                    }
                };
            }
            UtilityFocus::Detail => self.mcp_utility_begin_edit(state),
        }
    }

    fn mcp_utility_begin_edit(&mut self, state: &mut UtilityState) {
        if state.raw_json {
            if let Some(bridge) = self.mcp_utility_bridge.as_mut() {
                bridge.edit_backup = Some(state.raw_text.clone());
            }
            state.editing = true;
            state.status_line = "Editing raw JSON · Enter done · Esc cancel".to_string();
            return;
        }
        let Some(field) = state.form.get(state.form_sel) else {
            state.status_line = match state.tab {
                UtilityTab::Tools | UtilityTab::Prompts => {
                    "No argument fields — Ctrl+R runs with {} · j for raw JSON".to_string()
                }
                _ => "Nothing editable on this tab".to_string(),
            };
            return;
        };
        let (name, ty, required) = (field.name.clone(), field.ty.clone(), field.required);
        if let Some(bridge) = self.mcp_utility_bridge.as_mut() {
            bridge.edit_backup = Some(field.value.clone());
        }
        state.focus = UtilityFocus::Detail;
        state.editing = true;
        state.status_line = format!(
            "Editing {name} ({ty}{}) · Enter done · Esc cancel",
            if required { ", required" } else { "" }
        );
    }

    /// Ctrl+R / F5: run the selected tool test call (user-approved),
    /// read the selected resource, or fetch+stage the selected prompt.
    fn mcp_utility_run(&mut self, state: &mut UtilityState) {
        match state.tab {
            UtilityTab::Tools => {
                let Some(tool) = state.selected_tool().cloned() else {
                    state.status_line =
                        "No tool selected — connect a server first (r)".to_string();
                    return;
                };
                if let Err(reason) = gate_server(state, &tool.server) {
                    state.status_line = reason;
                    return;
                }
                let args = match state.current_args() {
                    Ok(args) => args,
                    Err(e) => {
                        state.status_line = format!("Arguments invalid: {e}");
                        return;
                    }
                };
                let sent = self.mcp_utility_send(
                    UtilityReq::Call {
                        server: tool.server.clone(),
                        tool: tool.name.clone(),
                        args,
                    },
                    true,
                );
                if sent {
                    state.busy = true;
                    state.result_title = format!("{}__{}", tool.server, tool.name);
                    state.status_line = format!(
                        "Calling {}__{} (authority {}, approved by your test run)…",
                        tool.server, tool.name, tool.authority
                    );
                } else {
                    state.status_line =
                        "MCP utility worker unavailable — Esc and reopen".to_string();
                }
            }
            UtilityTab::Resources => {
                let Some(resource) = state.selected_resource().cloned() else {
                    state.status_line = "No resource selected".to_string();
                    return;
                };
                if let Err(reason) = gate_server(state, &resource.server) {
                    state.status_line = reason;
                    return;
                }
                let sent = self.mcp_utility_send(
                    UtilityReq::ReadResource {
                        server: resource.server.clone(),
                        uri: resource.uri.clone(),
                    },
                    true,
                );
                if sent {
                    state.busy = true;
                    state.status_line =
                        format!("Reading {} from {}…", resource.uri, resource.server);
                } else {
                    state.status_line =
                        "MCP utility worker unavailable — Esc and reopen".to_string();
                }
            }
            UtilityTab::Prompts => {
                let Some(prompt) = state.selected_prompt().cloned() else {
                    state.status_line = "No prompt selected".to_string();
                    return;
                };
                if let Err(reason) = gate_server(state, &prompt.server) {
                    state.status_line = reason;
                    return;
                }
                let args = match state.current_args() {
                    Ok(args) => args,
                    Err(e) => {
                        state.status_line = format!("Prompt arguments invalid: {e}");
                        return;
                    }
                };
                let sent = self.mcp_utility_send(
                    UtilityReq::GetPrompt {
                        server: prompt.server.clone(),
                        name: prompt.name.clone(),
                        args,
                    },
                    true,
                );
                if sent {
                    state.busy = true;
                    state.status_line = format!(
                        "Fetching prompt {} from {}…",
                        prompt.name, prompt.server
                    );
                } else {
                    state.status_line =
                        "MCP utility worker unavailable — Esc and reopen".to_string();
                }
            }
            UtilityTab::Log | UtilityTab::Config => {
                state.status_line =
                    "Nothing to run on this tab — switch to Tools/Resources/Prompts ([ ])"
                        .to_string();
            }
        }
    }

    fn mcp_utility_ping(&mut self, state: &mut UtilityState) {
        let Some(server) = state.selected_server().map(|s| s.name.clone()) else {
            state.status_line = "No server selected to ping".to_string();
            return;
        };
        let sent = self.mcp_utility_send(
            UtilityReq::Ping {
                server: server.clone(),
                quiet: false,
            },
            true,
        );
        if sent {
            state.busy = true;
            state.status_line = format!("Pinging {server}…");
        } else {
            state.status_line = "MCP utility worker unavailable — Esc and reopen".to_string();
        }
    }

    fn mcp_utility_save_test(&mut self, state: &mut UtilityState) {
        if state.tab != UtilityTab::Tools {
            state.status_line = "Saved tests are for tools — switch to the Tools tab".to_string();
            return;
        }
        let Some(tool) = state.selected_tool().cloned() else {
            state.status_line = "No tool selected to save a test for".to_string();
            return;
        };
        let args = match state.current_args() {
            Ok(args) => args,
            Err(e) => {
                state.status_line = format!("Arguments invalid, not saved: {e}");
                return;
            }
        };
        let mut n = state
            .saved
            .iter()
            .filter(|t| t.server == tool.server && t.tool == tool.name)
            .count()
            + 1;
        let mut name = format!("{}-{n}", tool.name);
        while state
            .saved
            .iter()
            .any(|t| t.server == tool.server && t.tool == tool.name && t.name == name)
        {
            n += 1;
            name = format!("{}-{n}", tool.name);
        }
        state.saved.push(SavedTest {
            server: tool.server.clone(),
            tool: tool.name.clone(),
            name: name.clone(),
            args_json: serde_json::to_string(&args).unwrap_or_default(),
        });
        let root = self.explorer.root.clone();
        state.status_line = match save_saved_tests(&root, &state.saved) {
            Ok(()) => format!(
                "Saved test {name:?} for {}__{} to {} — b batch-runs saved tests",
                tool.server,
                tool.name,
                saved_tests_path(&root).display()
            ),
            Err(e) => format!(
                "Test {name:?} kept in memory only — saving failed: {e}"
            ),
        };
    }

    fn mcp_utility_batch(&mut self, state: &mut UtilityState) {
        if state.tab != UtilityTab::Tools {
            state.status_line = "Batch runs saved tool tests — switch to the Tools tab".to_string();
            return;
        }
        let Some(tool) = state.selected_tool().cloned() else {
            state.status_line = "No tool selected for batch run".to_string();
            return;
        };
        if let Err(reason) = gate_server(state, &tool.server) {
            state.status_line = reason;
            return;
        }
        let tests: Vec<SavedTest> = state
            .saved
            .iter()
            .filter(|t| t.server == tool.server && t.tool == tool.name)
            .cloned()
            .collect();
        if tests.is_empty() {
            state.status_line = format!(
                "No saved tests for {}__{} — fill args and press s",
                tool.server, tool.name
            );
            return;
        }
        state.result_title = format!("Batch: {}__{} ({} saved)", tool.server, tool.name, tests.len());
        state.result_text.clear();
        state.result_scroll = 0;
        let mut sent = 0usize;
        let mut invalid = 0usize;
        for test in &tests {
            match serde_json::from_str::<Value>(&test.args_json) {
                Ok(args) if args.is_object() => {
                    if self.mcp_utility_send(
                        UtilityReq::Call {
                            server: tool.server.clone(),
                            tool: tool.name.clone(),
                            args,
                        },
                        true,
                    ) {
                        sent += 1;
                    }
                }
                _ => invalid += 1,
            }
        }
        state.busy = sent > 0;
        state.status_line = format!(
            "Batch-running {sent} saved test(s) for {}__{} (each approved by your batch run){}",
            tool.server,
            tool.name,
            if invalid > 0 {
                format!(" · {invalid} skipped (invalid saved JSON)")
            } else {
                String::new()
            }
        );
    }

    fn mcp_utility_subscribe(&mut self, state: &mut UtilityState) {
        if state.tab != UtilityTab::Resources {
            state.status_line =
                "Subscriptions are for resources — switch to the Resources tab".to_string();
            return;
        }
        let Some(resource) = state.selected_resource().cloned() else {
            state.status_line = "No resource selected to subscribe to".to_string();
            return;
        };
        if let Err(reason) = gate_server(state, &resource.server) {
            state.status_line = reason;
            return;
        }
        let subscribed = self
            .mcp_utility_bridge
            .as_ref()
            .is_some_and(|b| {
                b.subscribed
                    .iter()
                    .any(|(s, u)| s == &resource.server && u == &resource.uri)
            });
        let sent = self.mcp_utility_send(
            UtilityReq::Subscribe {
                server: resource.server.clone(),
                uri: resource.uri.clone(),
                sub: !subscribed,
            },
            true,
        );
        if sent {
            state.busy = true;
            state.status_line = format!(
                "{} {} on {}…",
                if subscribed {
                    "Unsubscribing from"
                } else {
                    "Subscribing to"
                },
                resource.uri,
                resource.server
            );
        } else {
            state.status_line = "MCP utility worker unavailable — Esc and reopen".to_string();
        }
    }

    /// `o`: open the first existing MCP config file in the editor.
    /// Returns whether the page stays open (it closes when a file
    /// opens so the editor is visible).
    fn mcp_utility_open_config(&mut self, state: &mut UtilityState) -> bool {
        let found = state
            .checked_files
            .iter()
            .filter_map(|entry| entry.strip_suffix(" (found)"))
            .map(PathBuf::from)
            .find(|p| p.is_file());
        match found {
            Some(path) => {
                self.mcp_utility_teardown();
                self.open_file(&path);
                self.toast(
                    format!(
                        "Opened {} — reopen MCP Utility to reconnect after editing",
                        path.display()
                    ),
                    ToastKind::Info,
                );
                false
            }
            None => {
                state.tab = UtilityTab::Config;
                state.result_title = "No MCP config file found".to_string();
                state.result_text = template_config().to_string();
                state.result_scroll = 0;
                state.status_line =
                    "No config file exists yet — create .mcp.json from the template, then r"
                        .to_string();
                true
            }
        }
    }

    /// `i`: stage a mention for the selected item in the agent input
    /// and switch to the agent panel. Returns whether the page stays
    /// open (it closes when something was staged).
    fn mcp_utility_insert_mention(&mut self, state: &mut UtilityState) -> bool {
        let text = match state.tab {
            UtilityTab::Resources => state
                .selected_resource()
                .map(|r| format!("@{}:{}", r.server, r.uri)),
            UtilityTab::Prompts => state.selected_prompt().map(|p| {
                format!("/mcp:{}:{} ", slug_part(&p.server), slug_part(&p.name))
            }),
            UtilityTab::Tools => state.selected_tool().map(|t| {
                let args = state
                    .current_args()
                    .map(|a| a.to_string())
                    .unwrap_or_else(|_| "{}".to_string());
                format!(
                    "Call MCP tool {}__{} with arguments {args}; show the exact call and wait for my approval before executing.",
                    t.server, t.name
                )
            }),
            UtilityTab::Log | UtilityTab::Config => None,
        };
        let Some(text) = text else {
            state.status_line =
                "Nothing to insert on this tab — select a tool/resource/prompt first".to_string();
            return true;
        };
        if !self.agent.input.is_empty() && !self.agent.input.ends_with(char::is_whitespace) {
            self.agent.input.push(' ');
        }
        self.agent.input.push_str(&text);
        self.agent.cursor = self.agent.input.chars().count();
        self.mcp_utility_teardown();
        self.show_agent = true;
        self.focus = Focus::Agent;
        self.toast(
            "Staged in agent input — review and send",
            ToastKind::Info,
        );
        false
    }
}
