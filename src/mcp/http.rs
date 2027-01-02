//! Streamable HTTP transport (MCP 2025-03-26): JSON-RPC over POST with
//! `Mcp-Session-Id` session tracking, `MCP-Protocol-Version` header, and
//! responses accepted as plain JSON or as an SSE stream (`text/event-stream`)
//! whose events may interleave server-initiated requests and notifications
//! before the response. Server requests received inline are answered by a
//! follow-up POST, per spec.
//!
//! Standalone GET SSE opens after handshake (`open_get_sse`); OAuth
//! discovery/PKCE flow/refresh executes below (`discover_oauth`,
//! `OAuthFlow`), tokens in `OAuthTokenStore` (0600, private path),
//! never in workspace settings or logs.

use std::io::Read;
use std::time::Duration;

use serde_json::{Value, json};

use crate::mcp::client::PROTOCOL_VERSION;

const MAX_BODY_BYTES: u64 = 16 * 1024 * 1024;

pub struct HttpTransport {
    pub url: String,
    agent: ureq::Agent,
    session_id: Option<String>,
    /// (header name, value) auth headers resolved from env at connect.
    auth_headers: Vec<(String, String)>,
    pub protocol_version: Option<String>,
}

impl HttpTransport {
    /// `env_keys` are names only (autodiscovery never carries values);
    /// values are read from this process's environment here. A key whose
    /// name mentions TOKEN/API_KEY/AUTHORIZATION becomes a Bearer header
    /// unless it is literally an `X-…` header name.
    pub fn new(url: String, env_keys: &[String], timeout: Duration) -> Self {
        let mut auth_headers = Vec::new();
        for key in env_keys {
            let Ok(value) = std::env::var(key) else {
                continue;
            };
            if value.is_empty() {
                continue;
            }
            let upper = key.to_ascii_uppercase();
            if upper.starts_with("X-") {
                auth_headers.push((key.clone(), value));
            } else if upper.contains("TOKEN")
                || upper.contains("API_KEY")
                || upper.contains("APIKEY")
                || upper.contains("AUTHORIZATION")
            {
                let value = if value.to_ascii_lowercase().starts_with("bearer ") {
                    value
                } else {
                    format!("Bearer {value}")
                };
                auth_headers.push(("Authorization".to_string(), value));
            }
        }
        Self {
            url,
            agent: ureq::Agent::config_builder()
                .http_status_as_error(false)
                .timeout_global(Some(timeout))
                .timeout_connect(Some(Duration::from_secs(10)))
                .build()
                .new_agent(),
            session_id: None,
            auth_headers,
            protocol_version: None,
        }
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    fn post(&mut self, body: &Value) -> Result<(u16, Option<String>, String, String), String> {
        let mut req = self
            .agent
            .post(&self.url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");
        if let Some(session) = &self.session_id {
            req = req.header("Mcp-Session-Id", session);
        }
        if let Some(version) = &self.protocol_version {
            req = req.header("MCP-Protocol-Version", version);
        }
        for (name, value) in &self.auth_headers {
            req = req.header(name, value);
        }
        let resp = req
            .send(body.to_string())
            .map_err(|e| format!("POST {} failed: {e}", self.url))?;
        let status = resp.status().as_u16();
        let session = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        if let Some(session) = &session {
            self.session_id = Some(session.clone());
        }
        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let mut text = String::new();
        let _ = resp
            .into_body()
            .into_reader()
            .take(MAX_BODY_BYTES)
            .read_to_string(&mut text);
        Ok((status, session, content_type, text))
    }

    /// POST one raw JSON-RPC message (reply to a server-initiated
    /// request received on the GET SSE stream).
    pub fn post_json(&mut self, body: &Value) -> Result<(), String> {
        let (status, _, _, text) = self.post(body)?;
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(format!("reply POST rejected: HTTP {status} {}", snippet(&text)))
        }
    }

    /// Send a notification (no response expected; 202/200/204 all fine).
    pub fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        let (status, _, _, text) = self.post(&json!({
            "jsonrpc": "2.0", "method": method, "params": params
        }))?;
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(format!(
                "notification {method} rejected: HTTP {status} {}",
                snippet(&text)
            ))
        }
    }

    /// One JSON-RPC round trip. `answer` handles server-initiated requests
    /// interleaved in an SSE response; `on_notification` collects the rest.
    /// Returns the `result` value, or an error naming the HTTP/JSON-RPC
    /// failure. A 404 with a live session id means the session expired:
    /// it is cleared and reported so the caller can reconnect.
    pub fn request(
        &mut self,
        id: u64,
        method: &str,
        params: Value,
        answer: &mut dyn FnMut(&Value) -> Value,
        on_notification: &mut dyn FnMut(&Value),
    ) -> Result<Value, String> {
        let (status, _, content_type, text) = self.post(&json!({
            "jsonrpc": "2.0", "id": id, "method": method, "params": params
        }))?;
        if status == 404 && self.session_id.is_some() {
            self.session_id = None;
            return Err(format!(
                "{method}: MCP session expired (HTTP 404); reconnect required"
            ));
        }
        if status == 401 || status == 403 {
            return Err(format!(
                "{method}: HTTP {status} — server requires authorization \
                 (run the MCP OAuth flow for this server, or provide a token env var)"
            ));
        }
        if !(200..300).contains(&status) {
            return Err(format!("{method}: HTTP {status} {}", snippet(&text)));
        }
        let messages = parse_response_messages(&content_type, &text)?;
        let mut response = None;
        for msg in messages {
            if msg.get("id").and_then(Value::as_u64) == Some(id)
                && (msg.get("result").is_some() || msg.get("error").is_some())
            {
                response = Some(msg);
            } else if msg.get("method").is_some() && msg.get("id").is_some() {
                // Server-initiated request: answer via follow-up POST.
                let reply = answer(&msg);
                let _ = self.post(&reply);
            } else if msg.get("method").is_some() {
                on_notification(&msg);
            }
        }
        let msg =
            response.ok_or_else(|| format!("{method}: no JSON-RPC response in HTTP reply"))?;
        if let Some(error) = msg.get("error") {
            let text = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(format!("{method}: {text}"));
        }
        Ok(msg.get("result").cloned().unwrap_or(Value::Null))
    }

    /// Best-effort session termination (DELETE), per spec.
    pub fn terminate(&mut self) {
        if self.session_id.is_none() {
            return;
        }
        let mut req = self.agent.delete(&self.url);
        if let Some(session) = &self.session_id {
            req = req.header("Mcp-Session-Id", session);
        }
        for (name, value) in &self.auth_headers {
            req = req.header(name, value);
        }
        let _ = req.call();
        self.session_id = None;
    }
}

fn snippet(text: &str) -> String {
    let trimmed = text.trim();
    let mut out: String = trimmed.chars().take(200).collect();
    if trimmed.chars().count() > 200 {
        out.push('…');
    }
    out
}

/// Parse an HTTP response body into JSON-RPC messages: a single JSON
/// object/array, or SSE `data:` events (multi-line data joined, comments
/// and `event:`/`id:` lines ignored, `[DONE]` tolerated).
pub fn parse_response_messages(content_type: &str, body: &str) -> Result<Vec<Value>, String> {
    if content_type.contains("text/event-stream") {
        return Ok(parse_sse_events(body));
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    // Some servers mislabel SSE as JSON; sniff the event-stream shape.
    if trimmed.starts_with("event:") || trimmed.starts_with("data:") {
        return Ok(parse_sse_events(body));
    }
    let value: Value =
        serde_json::from_str(trimmed).map_err(|e| format!("invalid JSON response: {e}"))?;
    Ok(match value {
        Value::Array(items) => items,
        other => vec![other],
    })
}

pub fn parse_sse_events(body: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut data_lines: Vec<&str> = Vec::new();
    let mut flush = |data_lines: &mut Vec<&str>, out: &mut Vec<Value>| {
        if data_lines.is_empty() {
            return;
        }
        let data = data_lines.join("\n");
        data_lines.clear();
        let data = data.trim();
        if data.is_empty() || data == "[DONE]" {
            return;
        }
        if let Ok(value) = serde_json::from_str::<Value>(data) {
            out.push(value);
        }
    };
    for line in body.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            flush(&mut data_lines, &mut out);
        } else if let Some(data) = line.strip_prefix("data:") {
            data_lines.push(data.strip_prefix(' ').unwrap_or(data));
        }
        // `event:`, `id:`, `retry:`, `:` comments: ignored.
    }
    flush(&mut data_lines, &mut out);
    out
}

/// Initialize params shared by both transports.
pub fn initialize_params() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {
            "sampling": {},
            "roots": { "listChanged": true },
            "elicitation": {}
        },
        "clientInfo": { "name": "term-ed", "version": env!("CARGO_PKG_VERSION") }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_parsing_interleaved() {
        let body = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":{}}\n\n\
                    : keepalive\ndata: {\"jsonrpc\":\"2.0\",\"id\":7,\n\
                    data: \"result\":{\"ok\":true}}\n\ndata: [DONE]\n\n";
        let msgs = parse_sse_events(body);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[1]["result"]["ok"], json!(true));
    }

    #[test]
    fn json_and_mislabeled_sse() {
        let msgs = parse_response_messages("application/json", r#"{"id":1,"result":{}}"#).unwrap();
        assert_eq!(msgs.len(), 1);
        let msgs =
            parse_response_messages("application/json", "data: {\"id\":2,\"result\":{}}\n\n")
                .unwrap();
        assert_eq!(msgs[0]["id"], json!(2));
        assert!(parse_response_messages("application/json", "not json").is_err());
    }
}

// ---------- Round 40: standalone GET SSE + OAuth (MCP 2025-06-18 auth) ----------

/// Incremental SSE parser for the standalone GET stream: feed lines as
/// they arrive off the socket, get complete JSON-RPC messages. (The
/// POST path still parses whole bodies via `parse_sse_events`.)
#[derive(Debug, Default)]
pub struct SseStreamParser {
    data_lines: Vec<String>,
    pub last_event_id: Option<String>,
    pub retry_ms: Option<u64>,
}

impl SseStreamParser {
    pub fn new() -> Self {
        Self::default()
    }
    /// Feed one line (without newline). Returns a message on blank line.
    pub fn feed_line(&mut self, line: &str) -> Option<Value> {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            if self.data_lines.is_empty() {
                return None;
            }
            let data = self.data_lines.join("\n");
            self.data_lines.clear();
            let data = data.trim();
            if data.is_empty() || data == "[DONE]" {
                return None;
            }
            return serde_json::from_str(data).ok();
        }
        if let Some(data) = line.strip_prefix("data:") {
            self.data_lines
                .push(data.strip_prefix(' ').unwrap_or(data).to_string());
        } else if let Some(id) = line.strip_prefix("id:") {
            self.last_event_id = Some(id.trim().to_string());
        } else if let Some(retry) = line.strip_prefix("retry:") {
            self.retry_ms = retry.trim().parse().ok();
        }
        None
    }
    /// Feed an arbitrary chunk (partial lines buffered by caller via
    /// `BufRead::lines` in `open_get_sse`; here split on '\n').
    pub fn feed_chunk(&mut self, chunk: &str) -> Vec<Value> {
        chunk
            .split('\n')
            .filter_map(|l| self.feed_line(l))
            .collect()
    }
}

impl HttpTransport {
    /// Replace/insert the bearer credential (OAuth token or env token).
    /// Value is held in memory only; never logged by this module.
    pub fn set_bearer_token(&mut self, token: &str) {
        self.auth_headers
            .retain(|(name, _)| !name.eq_ignore_ascii_case("authorization"));
        if !token.is_empty() {
            self.auth_headers
                .push(("Authorization".into(), format!("Bearer {token}")));
        }
    }

    pub fn has_bearer_token(&self) -> bool {
        self.auth_headers
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case("authorization"))
    }

    /// Open the standalone GET SSE stream (server→client notifications
    /// and requests outside a POST). Spawns a reader thread; messages
    /// arrive on the channel. `Err` on 405 (server offers no GET
    /// stream — spec-legal) or other non-200, so callers fall back to
    /// POST-only honestly. Dropping the receiver ends the thread at
    /// the next event; `Last-Event-ID` resumption is the caller's via
    /// `resume_from`.
    pub fn open_get_sse(
        &self,
        resume_from: Option<&str>,
    ) -> Result<std::sync::mpsc::Receiver<Value>, String> {
        // Dedicated agent: the POST agent's global timeout would kill
        // a healthy long-lived stream; only connect is bounded.
        let sse_agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(10)))
            .build()
            .new_agent();
        let mut req = sse_agent
            .get(&self.url)
            .header("Accept", "text/event-stream");
        if let Some(session) = &self.session_id {
            req = req.header("Mcp-Session-Id", session);
        }
        if let Some(version) = &self.protocol_version {
            req = req.header("MCP-Protocol-Version", version);
        }
        if let Some(id) = resume_from {
            req = req.header("Last-Event-ID", id);
        }
        for (name, value) in &self.auth_headers {
            req = req.header(name, value);
        }
        let resp = req
            .call()
            .map_err(|e| format!("GET {} (SSE) failed: {e}", self.url))?;
        let status = resp.status().as_u16();
        if status == 405 {
            return Err("server offers no standalone GET SSE stream (405)".into());
        }
        if status != 200 {
            return Err(format!("GET SSE stream: HTTP {status}"));
        }
        let (tx, rx) = std::sync::mpsc::channel::<Value>();
        std::thread::spawn(move || {
            use std::io::BufRead;
            let reader = std::io::BufReader::new(resp.into_body().into_reader());
            let mut parser = SseStreamParser::new();
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if let Some(msg) = parser.feed_line(&line)
                    && tx.send(msg).is_err()
                {
                    break;
                }
            }
        });
        Ok(rx)
    }
}

/// Parsed `WWW-Authenticate: Bearer …` challenge from a 401.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OAuthChallenge {
    pub resource_metadata: Option<String>,
    pub scope: Option<String>,
    pub error: Option<String>,
}

pub fn parse_www_authenticate(header: &str) -> OAuthChallenge {
    let mut out = OAuthChallenge::default();
    for part in header.split(',') {
        let part = part.trim().trim_start_matches("Bearer").trim();
        if let Some((k, v)) = part.split_once('=') {
            let v = v.trim().trim_matches('"').to_string();
            match k.trim() {
                "resource_metadata" => out.resource_metadata = Some(v),
                "scope" => out.scope = Some(v),
                "error" => out.error = Some(v),
                _ => {}
            }
        }
    }
    out
}

/// RFC 9728 protected-resource metadata (subset term-ed consumes).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProtectedResourceMetadata {
    pub resource: String,
    pub authorization_servers: Vec<String>,
    pub scopes_supported: Vec<String>,
}

impl ProtectedResourceMetadata {
    pub fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            resource: v.get("resource")?.as_str()?.to_string(),
            authorization_servers: str_list(v, "authorization_servers"),
            scopes_supported: str_list(v, "scopes_supported"),
        })
    }
}

/// RFC 8414 authorization-server metadata (subset).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuthorizationServerMetadata {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub registration_endpoint: Option<String>,
    pub code_challenge_methods_supported: Vec<String>,
}

impl AuthorizationServerMetadata {
    pub fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            issuer: v.get("issuer")?.as_str()?.to_string(),
            authorization_endpoint: v.get("authorization_endpoint")?.as_str()?.to_string(),
            token_endpoint: v.get("token_endpoint")?.as_str()?.to_string(),
            registration_endpoint: v
                .get("registration_endpoint")
                .and_then(Value::as_str)
                .map(str::to_string),
            code_challenge_methods_supported: str_list(
                v,
                "code_challenge_methods_supported",
            ),
        })
    }
    pub fn supports_pkce_s256(&self) -> bool {
        self.code_challenge_methods_supported
            .iter()
            .any(|m| m == "S256")
    }
}

fn str_list(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// OAuth tokens. Storage is the caller's secure store via
/// `to_json`/`from_json`; this type never renders token values
/// (`summary` is value-free) and expiry is caller-clock checked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OAuthTokenSet {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at_unix: Option<i64>,
    pub scope: Option<String>,
}

impl OAuthTokenSet {
    pub fn from_token_response(v: &Value, now_unix: i64) -> Option<Self> {
        Some(Self {
            access_token: v.get("access_token")?.as_str()?.to_string(),
            refresh_token: v
                .get("refresh_token")
                .and_then(Value::as_str)
                .map(str::to_string),
            expires_at_unix: v
                .get("expires_in")
                .and_then(Value::as_i64)
                .map(|s| now_unix + s),
            scope: v.get("scope").and_then(Value::as_str).map(str::to_string),
        })
    }
    /// Expired or within 30s of expiry (refresh before use).
    pub fn needs_refresh(&self, now_unix: i64) -> bool {
        self.expires_at_unix
            .is_some_and(|exp| now_unix + 30 >= exp)
    }
    pub fn summary(&self) -> String {
        format!(
            "oauth token present (refresh: {}, expires_at: {:?}, scope: {})",
            if self.refresh_token.is_some() { "yes" } else { "no" },
            self.expires_at_unix,
            self.scope.as_deref().unwrap_or("-")
        )
    }
    pub fn to_json(&self) -> Value {
        json!({
            "access_token": self.access_token,
            "refresh_token": self.refresh_token,
            "expires_at_unix": self.expires_at_unix,
            "scope": self.scope,
        })
    }
    pub fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            access_token: v.get("access_token")?.as_str()?.to_string(),
            refresh_token: v
                .get("refresh_token")
                .and_then(Value::as_str)
                .map(str::to_string),
            expires_at_unix: v.get("expires_at_unix").and_then(Value::as_i64),
            scope: v.get("scope").and_then(Value::as_str).map(str::to_string),
        })
    }
}

fn pct(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// PKCE S256 challenge for a verifier (RFC 7636).
pub fn pkce_s256_challenge(verifier: &str) -> String {
    use base64::Engine;
    let hex = crate::core::ai_live_r37_agent::sha256_hex(verifier.as_bytes());
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .filter_map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Authorization URL for the browser leg (caller opens it; the
/// redirect/code capture is a surface concern, not faked here).
pub fn authorize_url(
    meta: &AuthorizationServerMetadata,
    client_id: &str,
    redirect_uri: &str,
    resource: &str,
    scope: Option<&str>,
    state: &str,
    code_verifier: &str,
) -> String {
    let mut url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&resource={}&state={}\
         &code_challenge={}&code_challenge_method=S256",
        meta.authorization_endpoint,
        pct(client_id),
        pct(redirect_uri),
        pct(resource),
        pct(state),
        pkce_s256_challenge(code_verifier),
    );
    if let Some(scope) = scope {
        url.push_str(&format!("&scope={}", pct(scope)));
    }
    url
}

/// Form body for the token endpoint (code exchange or refresh).
pub fn token_request_body(
    grant: &str,
    client_id: &str,
    resource: &str,
    code_or_refresh: &str,
    redirect_uri: Option<&str>,
    code_verifier: Option<&str>,
) -> String {
    let field = if grant == "refresh_token" {
        "refresh_token"
    } else {
        "code"
    };
    let mut body = format!(
        "grant_type={}&client_id={}&resource={}&{}={}",
        pct(grant),
        pct(client_id),
        pct(resource),
        field,
        pct(code_or_refresh),
    );
    if let Some(r) = redirect_uri {
        body.push_str(&format!("&redirect_uri={}", pct(r)));
    }
    if let Some(v) = code_verifier {
        body.push_str(&format!("&code_verifier={}", pct(v)));
    }
    body
}

#[cfg(test)]
mod oauth_sse_tests {
    use super::*;

    #[test]
    fn incremental_sse_and_oauth_types() {
        let mut p = SseStreamParser::new();
        assert!(p.feed_line("id: 42").is_none());
        assert!(p.feed_line("data: {\"jsonrpc\":\"2.0\",").is_none());
        let msg = p.feed_line("data: \"method\":\"notifications/x\"}").unwrap_or(Value::Null);
        assert_eq!(msg, Value::Null); // not dispatched until blank line
        let msg = p.feed_line("").unwrap();
        assert_eq!(msg["method"], json!("notifications/x"));
        assert_eq!(p.last_event_id.as_deref(), Some("42"));

        let ch = parse_www_authenticate(
            "Bearer resource_metadata=\"https://x/.well-known/oauth-protected-resource\", scope=\"mcp:read\"",
        );
        assert_eq!(ch.scope.as_deref(), Some("mcp:read"));
        assert!(ch.resource_metadata.unwrap().contains("oauth-protected-resource"));

        // RFC 7636 appendix B vector.
        assert_eq!(
            pkce_s256_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let tokens = OAuthTokenSet::from_token_response(
            &json!({"access_token":"SECRETVAL","refresh_token":"r","expires_in":3600}),
            1_000,
        )
        .unwrap();
        assert!(!tokens.needs_refresh(1_000));
        assert!(tokens.needs_refresh(4_600));
        assert!(!tokens.summary().contains("SECRETVAL"));
        let body = token_request_body("refresh_token", "cid", "https://res", "r t", None, None);
        assert!(body.contains("refresh_token=r%20t"));
    }
}

// ---------- Round 41: OAuth execution (discovery, flow, store) ----------

/// Everything one OAuth run needs, discovered from the server.
#[derive(Clone, Debug)]
pub struct OAuthDiscovery {
    pub resource: String,
    pub authorization: AuthorizationServerMetadata,
    pub scope: Option<String>,
}

fn oauth_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .timeout_connect(Some(Duration::from_secs(10)))
        .build()
        .new_agent()
}

fn get_json(url: &str) -> Result<Value, String> {
    let resp = oauth_agent()
        .get(url)
        .header("Accept", "application/json")
        .call()
        .map_err(|e| format!("GET {url}: {e}"))?;
    let status = resp.status().as_u16();
    let mut text = String::new();
    let _ = resp
        .into_body()
        .into_reader()
        .take(1024 * 1024)
        .read_to_string(&mut text);
    if !(200..300).contains(&status) {
        return Err(format!("GET {url}: HTTP {status}"));
    }
    serde_json::from_str(&text).map_err(|e| format!("GET {url}: not JSON ({e})"))
}

/// `scheme://authority` of a URL, for well-known discovery.
pub fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split('/').next()?;
    (!authority.is_empty()).then(|| format!("{scheme}://{authority}"))
}

/// RFC 9728 → RFC 8414 discovery. `challenge` (from a 401
/// WWW-Authenticate) names the protected-resource metadata directly;
/// otherwise the well-known path on the server origin is tried.
pub fn discover_oauth(
    server_url: &str,
    challenge: Option<&OAuthChallenge>,
) -> Result<OAuthDiscovery, String> {
    let metadata_url = match challenge.and_then(|c| c.resource_metadata.clone()) {
        Some(url) => url,
        None => {
            let origin = origin_of(server_url)
                .ok_or_else(|| format!("cannot parse origin of {server_url}"))?;
            format!("{origin}/.well-known/oauth-protected-resource")
        }
    };
    let protected = ProtectedResourceMetadata::from_json(&get_json(&metadata_url)?)
        .ok_or_else(|| format!("{metadata_url}: malformed protected-resource metadata"))?;
    let issuer = protected
        .authorization_servers
        .first()
        .ok_or("protected-resource metadata lists no authorization server")?
        .trim_end_matches('/')
        .to_string();
    let as_url = format!("{issuer}/.well-known/oauth-authorization-server");
    let authorization = AuthorizationServerMetadata::from_json(&get_json(&as_url)?)
        .ok_or_else(|| format!("{as_url}: malformed authorization-server metadata"))?;
    if !authorization.supports_pkce_s256() {
        return Err(format!(
            "authorization server {issuer} does not advertise PKCE S256; refusing"
        ));
    }
    Ok(OAuthDiscovery {
        resource: protected.resource,
        scope: challenge
            .and_then(|c| c.scope.clone())
            .or_else(|| {
                (!protected.scopes_supported.is_empty())
                    .then(|| protected.scopes_supported.join(" "))
            }),
        authorization,
    })
}

/// Dynamic client registration (RFC 7591) when the AS offers it;
/// otherwise the caller supplies a pre-registered client id.
pub fn register_client(
    discovery: &OAuthDiscovery,
    redirect_uri: &str,
) -> Result<String, String> {
    let Some(endpoint) = &discovery.authorization.registration_endpoint else {
        return Err(
            "authorization server offers no dynamic registration; \
             a pre-registered client id is required"
                .into(),
        );
    };
    let body = json!({
        "client_name": "term-ed",
        "redirect_uris": [redirect_uri],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    let resp = oauth_agent()
        .post(endpoint)
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .map_err(|e| format!("client registration: {e}"))?;
    let status = resp.status().as_u16();
    let mut text = String::new();
    let _ = resp
        .into_body()
        .into_reader()
        .take(1024 * 1024)
        .read_to_string(&mut text);
    if !(200..300).contains(&status) {
        return Err(format!("client registration: HTTP {status}"));
    }
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.get("client_id").and_then(Value::as_str).map(str::to_string))
        .ok_or_else(|| "client registration: no client_id in response".into())
}

fn post_token_form(
    discovery: &OAuthDiscovery,
    body: String,
) -> Result<OAuthTokenSet, String> {
    let resp = oauth_agent()
        .post(&discovery.authorization.token_endpoint)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("Accept", "application/json")
        .send(body)
        .map_err(|e| format!("token endpoint: {e}"))?;
    let status = resp.status().as_u16();
    let mut text = String::new();
    let _ = resp
        .into_body()
        .into_reader()
        .take(1024 * 1024)
        .read_to_string(&mut text);
    if !(200..300).contains(&status) {
        // Error body may echo request fields; surface only the OAuth
        // error code, never token material.
        let code = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| "unknown".into());
        return Err(format!("token endpoint: HTTP {status} ({code})"));
    }
    let value: Value =
        serde_json::from_str(&text).map_err(|e| format!("token endpoint: not JSON ({e})"))?;
    OAuthTokenSet::from_token_response(&value, now_unix())
        .ok_or_else(|| "token endpoint: no access_token in response".into())
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Refresh an expiring token set; the old refresh token is kept when
/// the AS does not rotate it.
pub fn refresh_tokens(
    discovery: &OAuthDiscovery,
    client_id: &str,
    tokens: &OAuthTokenSet,
) -> Result<OAuthTokenSet, String> {
    let refresh = tokens
        .refresh_token
        .as_deref()
        .ok_or("no refresh token stored; run the OAuth flow again")?;
    let mut next = post_token_form(
        discovery,
        token_request_body(
            "refresh_token",
            client_id,
            &discovery.resource,
            refresh,
            None,
            None,
        ),
    )?;
    if next.refresh_token.is_none() {
        next.refresh_token = tokens.refresh_token.clone();
    }
    Ok(next)
}

/// Stored OAuth state for one server: tokens + the metadata needed
/// to refresh without rediscovery. Persisted by [`OAuthTokenStore`].
#[derive(Clone, Debug)]
pub struct StoredOAuth {
    pub tokens: OAuthTokenSet,
    pub client_id: String,
    pub resource: String,
    pub token_endpoint: String,
    pub authorization_endpoint: String,
}

impl StoredOAuth {
    pub fn discovery(&self) -> OAuthDiscovery {
        OAuthDiscovery {
            resource: self.resource.clone(),
            scope: self.tokens.scope.clone(),
            authorization: AuthorizationServerMetadata {
                issuer: String::new(),
                authorization_endpoint: self.authorization_endpoint.clone(),
                token_endpoint: self.token_endpoint.clone(),
                registration_endpoint: None,
                code_challenge_methods_supported: vec!["S256".into()],
            },
        }
    }
    fn to_json(&self) -> Value {
        json!({
            "tokens": self.tokens.to_json(),
            "client_id": self.client_id,
            "resource": self.resource,
            "token_endpoint": self.token_endpoint,
            "authorization_endpoint": self.authorization_endpoint,
        })
    }
    fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            tokens: OAuthTokenSet::from_json(v.get("tokens")?)?,
            client_id: v.get("client_id")?.as_str()?.to_string(),
            resource: v.get("resource")?.as_str()?.to_string(),
            token_endpoint: v.get("token_endpoint")?.as_str()?.to_string(),
            authorization_endpoint: v
                .get("authorization_endpoint")?
                .as_str()?
                .to_string(),
        })
    }
}

/// Token persistence beside the other credentials: config dir (never
/// the workspace), `.credentials-` filename prefix so the private-
/// path guard covers it, 0600 on unix, atomic replace.
pub struct OAuthTokenStore;

impl OAuthTokenStore {
    pub fn path_for(server: &str) -> std::path::PathBuf {
        let clean: String = server
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        crate::config::config_dir().join(format!(".credentials-mcp-oauth-{clean}.json"))
    }
    pub fn load(server: &str) -> Option<StoredOAuth> {
        let text = std::fs::read_to_string(Self::path_for(server)).ok()?;
        StoredOAuth::from_json(&serde_json::from_str(&text).ok()?)
    }
    pub fn save(server: &str, stored: &StoredOAuth) -> Result<(), String> {
        let path = Self::path_for(server);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("oauth store: {e}"))?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, stored.to_json().to_string())
            .map_err(|e| format!("oauth store: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&tmp, &path).map_err(|e| format!("oauth store: {e}"))
    }
    pub fn remove(server: &str) {
        let _ = std::fs::remove_file(Self::path_for(server));
    }
    /// Value-free status line for panels.
    pub fn status_line(server: &str) -> String {
        match Self::load(server) {
            Some(stored) => format!(
                "{server}: {} (client {})",
                stored.tokens.summary(),
                stored.client_id
            ),
            None => format!("{server}: no OAuth token stored"),
        }
    }
}

/// One pending browser leg: authorize URL to show/open plus the
/// loopback listener that will capture the redirect code.
pub struct OAuthFlow {
    pub authorize_url: String,
    pub redirect_uri: String,
    listener: std::net::TcpListener,
    state: String,
    code_verifier: String,
    client_id: String,
    discovery: OAuthDiscovery,
}

impl OAuthFlow {
    /// Discover, register (or use `client_id`), bind the loopback
    /// callback, and build the authorize URL. The caller opens the
    /// URL; [`Self::wait_and_exchange`] blocks for the redirect.
    pub fn begin(
        server_url: &str,
        challenge: Option<&OAuthChallenge>,
        client_id: Option<&str>,
    ) -> Result<Self, String> {
        let discovery = discover_oauth(server_url, challenge)?;
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
            .map_err(|e| format!("oauth callback bind: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("oauth callback: {e}"))?
            .port();
        let redirect_uri = format!("http://127.0.0.1:{port}/callback");
        let client_id = match client_id {
            Some(id) if !id.is_empty() => id.to_string(),
            _ => register_client(&discovery, &redirect_uri)?,
        };
        let code_verifier = crate::mcp::server::generate_token()
            + &crate::mcp::server::generate_token();
        let state = crate::mcp::server::generate_token();
        let authorize_url = authorize_url(
            &discovery.authorization,
            &client_id,
            &redirect_uri,
            &discovery.resource,
            discovery.scope.as_deref(),
            &state,
            &code_verifier,
        );
        Ok(Self {
            authorize_url,
            redirect_uri,
            listener,
            state,
            code_verifier,
            client_id,
            discovery,
        })
    }

    /// Wait (bounded) for the browser redirect, verify `state`,
    /// exchange the code, and return the stored state to persist.
    pub fn wait_and_exchange(self, timeout: Duration) -> Result<StoredOAuth, String> {
        use std::io::{BufRead, Write};
        self.listener
            .set_nonblocking(true)
            .map_err(|e| format!("oauth callback: {e}"))?;
        let deadline = std::time::Instant::now() + timeout;
        let mut stream = loop {
            match self.listener.accept() {
                Ok((stream, _)) => break stream,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if std::time::Instant::now() >= deadline {
                        return Err(
                            "oauth flow timed out waiting for the browser redirect"
                                .into(),
                        );
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(e) => return Err(format!("oauth callback accept: {e}")),
            }
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let mut reader = std::io::BufReader::new(
            stream
                .try_clone()
                .map_err(|e| format!("oauth callback: {e}"))?,
        );
        let mut request_line = String::new();
        reader
            .read_line(&mut request_line)
            .map_err(|e| format!("oauth callback read: {e}"))?;
        let query = request_line
            .split_whitespace()
            .nth(1)
            .and_then(|path| path.split_once('?').map(|(_, q)| q.to_string()))
            .unwrap_or_default();
        let param = |name: &str| -> Option<String> {
            query.split('&').find_map(|pair| {
                let (k, v) = pair.split_once('=')?;
                (k == name).then(|| pct_decode(v))
            })
        };
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n\
             term-ed: authorization received, you can close this tab."
        );
        if let Some(error) = param("error") {
            return Err(format!("authorization server returned error: {error}"));
        }
        if param("state").as_deref() != Some(self.state.as_str()) {
            return Err("oauth state mismatch; refusing the code".into());
        }
        let code = param("code").ok_or("oauth redirect carried no code")?;
        let tokens = post_token_form(
            &self.discovery,
            token_request_body(
                "authorization_code",
                &self.client_id,
                &self.discovery.resource,
                &code,
                Some(&self.redirect_uri),
                Some(&self.code_verifier),
            ),
        )?;
        Ok(StoredOAuth {
            tokens,
            client_id: self.client_id,
            resource: self.discovery.resource.clone(),
            token_endpoint: self.discovery.authorization.token_endpoint.clone(),
            authorization_endpoint: self
                .discovery
                .authorization
                .authorization_endpoint
                .clone(),
        })
    }
}

fn pct_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod oauth_execution_tests {
    use super::*;

    #[test]
    fn origin_and_store_path_are_private_and_value_free() {
        assert_eq!(
            origin_of("https://mcp.example.com:8443/mcp?x=1").as_deref(),
            Some("https://mcp.example.com:8443")
        );
        assert_eq!(origin_of("not a url"), None);
        let path = OAuthTokenStore::path_for("my server/../etc");
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with(".credentials-mcp-oauth-"), "{name}");
        assert!(!name.contains('/'));
        assert!(crate::credentials::is_private_path(&path));
        // Stored JSON round-trips; summary never carries the token.
        let stored = StoredOAuth {
            tokens: OAuthTokenSet {
                access_token: "SECRETVAL".into(),
                refresh_token: Some("r".into()),
                expires_at_unix: Some(9_999_999_999),
                scope: Some("mcp:read".into()),
            },
            client_id: "cid".into(),
            resource: "https://mcp.example.com".into(),
            token_endpoint: "https://as.example/token".into(),
            authorization_endpoint: "https://as.example/authorize".into(),
        };
        let back = StoredOAuth::from_json(&stored.to_json()).unwrap();
        assert_eq!(back.client_id, "cid");
        assert!(!back.tokens.summary().contains("SECRETVAL"));
        assert_eq!(pct_decode("a%20b+c%3D"), "a b c=");
    }
}
