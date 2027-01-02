//! HTTP / REST client (UE-290): `.http` and `.rest` files as a first-class
//! editor surface, shared by the TUI and the desktop UI.
//!
//! What lives here:
//! - [`parse_http_file`] — parse the de-facto REST Client file format:
//!   `###` request separators with optional names, `@variable = value`
//!   definitions substituted as `{{variable}}` in URL, headers, and body,
//!   `#` / `//` comments outside the body, request lines, headers, and
//!   bodies. `# @name foo` naming is also understood.
//! - [`execute`] — run one request with ureq (the same HTTP stack the
//!   rest of term-ed uses), 30-second global timeout, response body
//!   capped at 2 MiB, and 4xx/5xx returned as ordinary responses rather
//!   than errors — an API client must show you the error body.
//! - [`HttpResponse::summary`] / [`HttpResponse::render`] — status line,
//!   headers, and pretty-printed JSON for display in either surface.
//! - [`curl_command`] — the shell-quoted curl equivalent of a request,
//!   for sharing or running in a terminal.
//! - [`apply_environment`] / [`parse_and_resolve`] (UE-337) — apply a
//!   `core::http_env` environment ([`EnvResolver`]) to a parsed
//!   request: `{{variables}}` left over after `@variable` substitution
//!   are resolved from the environment, with unresolved names
//!   reported instead of silently blanked.
//! - [`ResponseDiff`] / [`diff_summary`] (UE-337) — flat, display-ready
//!   diff of two responses (status line, header-change lines,
//!   prefixed body-diff lines, signed latency delta), built on
//!   `core::http_env::diff_responses`.
//!
//! Request-body file references (`< ./payload.json`) resolve via
//! [`resolve_body_file_ref`] with the `.http` file's directory (parsing
//! itself has no base directory). Not supported (documented, never
//! silently mangled): `{{name.response...}}` chaining and
//! `{{$dotenv ...}}` dynamic variables are left unsubstituted.

use std::collections::HashMap;
use std::io::Read;
use std::time::{Duration, Instant};

use super::http_env::{EnvResolver, Response as EnvResponse};

/// Methods [`execute`] will send.
pub const SUPPORTED_METHODS: [&str; 7] =
    ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

/// Global timeout for one [`execute`] call (connect through body read).
pub const TIMEOUT: Duration = Duration::from_secs(30);

/// Response body cap: 2 MiB. Bodies larger than this are truncated and
/// flagged via [`HttpResponse::truncated`].
pub const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Display cap for [`HttpResponse::render`]'s body section.
const MAX_RENDER_BODY_BYTES: usize = 64 * 1024;

/// One request parsed from a `.http` file (variables already substituted).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HttpRequest {
    /// Name from the `### name` separator or `# @name name`; empty when
    /// the request is unnamed.
    pub name: String,
    /// Uppercase HTTP method, e.g. `"GET"`.
    pub method: String,
    /// Full URL with `{{variables}}` substituted.
    pub url: String,
    /// Headers in file order, values substituted.
    pub headers: Vec<(String, String)>,
    /// Request body verbatim (variables substituted), trailing blank
    /// lines trimmed. Empty for bodyless requests.
    pub body: String,
}

impl HttpRequest {
    /// Name for lists/palettes: the declared name, or `METHOD url`.
    pub fn display_name(&self) -> String {
        if self.name.is_empty() {
            format!("{} {}", self.method, self.url)
        } else {
            self.name.clone()
        }
    }

    /// Value of the first header with this name (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Check the request is sendable: supported method, http/https URL
    /// with a host, and header names/values free of line breaks.
    pub fn validate(&self) -> Result<(), String> {
        let method = self.method.to_ascii_uppercase();
        if !SUPPORTED_METHODS.contains(&method.as_str()) {
            return Err(format!(
                "unsupported HTTP method {:?} (supported: {})",
                self.method,
                SUPPORTED_METHODS.join(", ")
            ));
        }
        let rest = self
            .url
            .strip_prefix("http://")
            .or_else(|| self.url.strip_prefix("https://"))
            .ok_or_else(|| format!("URL must start with http:// or https://: {}", self.url))?;
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        if host.is_empty() || host.contains(char::is_whitespace) {
            return Err(format!("URL has no host: {}", self.url));
        }
        if self.url.contains(char::is_whitespace) {
            return Err(format!("URL contains whitespace: {}", self.url));
        }
        for (name, value) in &self.headers {
            if name.is_empty()
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c))
            {
                return Err(format!("invalid header name: {name:?}"));
            }
            if value.contains(['\r', '\n']) {
                return Err(format!("header {name} value contains a line break"));
            }
        }
        Ok(())
    }
}

/// One executed response. 4xx/5xx are responses, not errors.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HttpResponse {
    /// Numeric status code, e.g. 200.
    pub status: u16,
    /// Canonical reason phrase, e.g. `"OK"` (empty for unknown codes).
    pub status_text: String,
    /// Response headers in wire order.
    pub headers: Vec<(String, String)>,
    /// Response body as text (lossy UTF-8), capped at [`MAX_BODY_BYTES`].
    pub body: String,
    /// Wall-clock milliseconds from send to body fully read.
    pub elapsed_ms: u128,
    /// True when the body exceeded [`MAX_BODY_BYTES`] and was cut.
    pub truncated: bool,
}

impl HttpResponse {
    /// Value of the first header with this name (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// True for 2xx statuses.
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// One line for status bars and lists:
    /// `200 OK · 123 ms · 1.2 KiB` (plus `· truncated` when capped).
    pub fn summary(&self) -> String {
        let mut out = format!("{}", self.status);
        if !self.status_text.is_empty() {
            out.push(' ');
            out.push_str(&self.status_text);
        }
        out.push_str(&format!(
            " · {} ms · {}",
            self.elapsed_ms,
            human_bytes(self.body.len())
        ));
        if self.truncated {
            out.push_str(" · truncated");
        }
        out
    }

    /// Full display text: status line, headers, blank line, then the
    /// body — pretty-printed when it parses as JSON, raw otherwise,
    /// capped for display with an explicit truncation note.
    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(&self.summary());
        out.push('\n');
        for (name, value) in &self.headers {
            out.push_str(&format!("{name}: {value}\n"));
        }
        out.push('\n');
        let display_body = match serde_json::from_str::<serde_json::Value>(self.body.trim()) {
            Ok(value) if !self.body.trim().is_empty() => {
                serde_json::to_string_pretty(&value).unwrap_or_else(|_| self.body.clone())
            }
            _ => self.body.clone(),
        };
        if display_body.len() > MAX_RENDER_BODY_BYTES {
            let mut cut = MAX_RENDER_BODY_BYTES;
            while cut > 0 && !display_body.is_char_boundary(cut) {
                cut -= 1;
            }
            out.push_str(&display_body[..cut]);
            out.push_str(&format!(
                "\n… [display truncated: {} of {} shown]",
                human_bytes(cut),
                human_bytes(display_body.len())
            ));
        } else {
            out.push_str(&display_body);
        }
        if self.truncated {
            out.push_str(&format!(
                "\n… [body truncated at {} during download]",
                human_bytes(MAX_BODY_BYTES)
            ));
        }
        out
    }
}

fn human_bytes(n: usize) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

// ---------------------------------------------------------------------------
// .http parsing
// ---------------------------------------------------------------------------

/// Substitute `{{name}}` occurrences from `vars`. Unknown names (and
/// dynamic forms like `{{$dotenv X}}` or `{{req.response.body}}`) are
/// left exactly as written.
fn substitute(text: &str, vars: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("{{") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        match after.find("}}") {
            Some(close) => {
                let name = after[..close].trim();
                match vars.get(name) {
                    Some(value) => out.push_str(value),
                    None => {
                        out.push_str("{{");
                        out.push_str(&after[..close]);
                        out.push_str("}}");
                    }
                }
                rest = &after[close + 2..];
            }
            None => {
                out.push_str("{{");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `@name = value` / `@name=value` variable definition. The name must be
/// a single identifier-ish token so a header or body line starting with
/// `@` is never mistaken for a definition.
fn parse_variable(line: &str) -> Option<(String, String)> {
    let rest = line.trim().strip_prefix('@')?;
    let (name, value) = rest.split_once('=')?;
    let name = name.trim();
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return None;
    }
    Some((name.to_string(), value.trim().to_string()))
}

/// `METHOD URL [HTTP/x.y]`, or a bare URL (implies GET, as in REST
/// Client). Returns `(method, url)`.
fn parse_request_line(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    let mut parts = line.split_whitespace();
    let first = parts.next()?;
    if first.starts_with("http://") || first.starts_with("https://") {
        return Some(("GET".to_string(), first.to_string()));
    }
    let method = first.to_ascii_uppercase();
    if !SUPPORTED_METHODS.contains(&method.as_str())
        && !matches!(method.as_str(), "TRACE" | "CONNECT")
    {
        return None;
    }
    let url = parts.next()?;
    // A trailing HTTP/x.y token is accepted and ignored; anything else
    // after the URL makes this not a request line.
    if let Some(extra) = parts.next() {
        if !extra.to_ascii_uppercase().starts_with("HTTP/") {
            return None;
        }
    }
    Some((method, url.to_string()))
}

fn is_comment(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with('#') || t.starts_with("//")
}

/// `# @name getUsers` / `// @name getUsers` naming comment.
fn comment_name(line: &str) -> Option<String> {
    let t = line.trim();
    let rest = t.strip_prefix('#').or_else(|| t.strip_prefix("//"))?.trim();
    let name = rest.strip_prefix("@name")?.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// Parse a `.http` / `.rest` file into requests, in file order.
///
/// Format rules implemented:
/// - `###` starts a new request; the rest of that line is its name.
///   Content before the first `###` is the first (unnamed) request.
/// - `@var = value` defines a variable; definitions apply to requests
///   that follow them and may reference earlier variables. `{{var}}` is
///   substituted in URL, header values, and body; unknown variables are
///   left as-is.
/// - `#` and `//` comment lines are ignored outside the body.
/// - The request line is `METHOD URL [HTTP/x.y]` or a bare URL (GET).
///   Following lines starting with `?` or `&` continue the query string.
/// - Headers (`Name: value`) run until the first blank line; the rest
///   until the next `###` is the body, verbatim (comments included),
///   with trailing blank lines trimmed.
/// - Blocks with no request line (variable-only or comment-only) produce
///   no request.
pub fn parse_http_file(text: &str) -> Vec<HttpRequest> {
    #[derive(PartialEq)]
    enum Phase {
        /// Before the request line: variables, comments, blanks.
        Pre,
        /// After the request line, collecting headers.
        Headers,
        /// After the blank line, collecting the verbatim body.
        Body,
    }

    let mut requests = Vec::new();
    let mut vars: HashMap<String, String> = HashMap::new();

    let mut name = String::new();
    let mut method = String::new();
    let mut url = String::new();
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut body_lines: Vec<String> = Vec::new();
    let mut phase = Phase::Pre;
    let mut have_request = false;

    // Flush the in-progress request. A closure can't easily borrow all
    // of this mutably, so it is a macro-free inline block via a function
    // on a small state tuple... simpler: repeat the flush code through
    // a local macro.
    macro_rules! flush {
        () => {
            if have_request {
                while body_lines.last().is_some_and(|l| l.trim().is_empty()) {
                    body_lines.pop();
                }
                requests.push(HttpRequest {
                    name: std::mem::take(&mut name),
                    method: std::mem::take(&mut method),
                    url: substitute(&std::mem::take(&mut url), &vars),
                    headers: std::mem::take(&mut headers)
                        .into_iter()
                        .map(|(k, v)| (k, substitute(&v, &vars)))
                        .collect(),
                    body: substitute(&body_lines.join("\n"), &vars),
                });
                body_lines.clear();
                have_request = false;
            } else {
                name.clear();
                headers.clear();
                body_lines.clear();
            }
        };
    }

    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();

        if trimmed.starts_with("###") {
            flush!();
            name = trimmed[3..].trim().to_string();
            phase = Phase::Pre;
            continue;
        }

        match phase {
            Phase::Pre => {
                if trimmed.is_empty() {
                    continue;
                }
                if is_comment(line) {
                    if let Some(n) = comment_name(line) {
                        if name.is_empty() {
                            name = n;
                        }
                    }
                    continue;
                }
                if let Some((var, value)) = parse_variable(line) {
                    let value = substitute(&value, &vars);
                    vars.insert(var, value);
                    continue;
                }
                if let Some((m, u)) = parse_request_line(line) {
                    method = m;
                    url = u;
                    have_request = true;
                    phase = Phase::Headers;
                    continue;
                }
                // Unrecognized pre-request content is ignored rather
                // than failing the whole file.
            }
            Phase::Headers => {
                if trimmed.is_empty() {
                    phase = Phase::Body;
                    continue;
                }
                if is_comment(line) {
                    continue;
                }
                if trimmed.starts_with('?') || trimmed.starts_with('&') {
                    url.push_str(trimmed);
                    continue;
                }
                if let Some((var, value)) = parse_variable(line) {
                    let value = substitute(&value, &vars);
                    vars.insert(var, value);
                    continue;
                }
                match trimmed.split_once(':') {
                    Some((hname, hvalue))
                        if !hname.trim().is_empty()
                            && hname
                                .trim()
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) =>
                    {
                        headers.push((hname.trim().to_string(), hvalue.trim().to_string()));
                    }
                    _ => {
                        // Not a header: the body started without its
                        // blank-line separator. Be lenient.
                        phase = Phase::Body;
                        body_lines.push(line.to_string());
                    }
                }
            }
            Phase::Body => {
                body_lines.push(line.to_string());
            }
        }
    }
    flush!();
    requests
}

// ---------------------------------------------------------------------------
// Environment application (UE-337)
// ---------------------------------------------------------------------------

/// Apply an environment to a parsed request: substitute
/// `{{variables}}` in the URL, header values, and body from
/// `resolver` (which expands nested references and applies its own
/// layer/override precedence). Name, method, and header names are
/// carried over untouched; the input request is not modified.
///
/// Returns the resolved request plus the names that could not be
/// resolved — undefined variables and variables caught in a reference
/// cycle alike — deduplicated in first-appearance order (URL, then
/// headers in order, then body). Unresolved references stay literal
/// (`{{name}}`) in the returned request so the failure is visible
/// exactly where it occurred; an empty `missing` list means the
/// request is fully resolved.
///
/// Layering with [`parse_http_file`]: `@variable` definitions are
/// substituted during parsing, so they win over the environment for
/// the placeholders they cover; the environment fills in whatever
/// placeholders remain.
pub fn apply_environment(req: &HttpRequest, resolver: &EnvResolver) -> (HttpRequest, Vec<String>) {
    let mut missing: Vec<String> = Vec::new();
    // Resolve one field, folding its unresolved names into `missing`.
    let resolve = |text: &str, missing: &mut Vec<String>| -> String {
        let resolved = resolver.resolve_template(text);
        for name in resolved.missing.iter().chain(resolved.cycles.iter()) {
            if !missing.contains(name) {
                missing.push(name.clone());
            }
        }
        resolved.text
    };
    let url = resolve(&req.url, &mut missing);
    let headers = req
        .headers
        .iter()
        .map(|(name, value)| (name.clone(), resolve(value, &mut missing)))
        .collect();
    let body = resolve(&req.body, &mut missing);
    (
        HttpRequest {
            name: req.name.clone(),
            method: req.method.clone(),
            url,
            headers,
            body,
        },
        missing,
    )
}

/// Parse a `.http` / `.rest` file and, when `resolver` is given,
/// apply that environment to every request (see
/// [`apply_environment`] for the `@variable`-vs-environment
/// layering). With `None` this is exactly [`parse_http_file`].
///
/// Convenience for surfaces that just need sendable requests: the
/// per-request missing-variable reports are discarded, so unresolved
/// placeholders remain literal in the output. Callers that need to
/// warn about them should use [`parse_http_file`] +
/// [`apply_environment`] directly.
pub fn parse_and_resolve(text: &str, resolver: Option<&EnvResolver>) -> Vec<HttpRequest> {
    let requests = parse_http_file(text);
    match resolver {
        Some(resolver) => requests
            .iter()
            .map(|req| apply_environment(req, resolver).0)
            .collect(),
        None => requests,
    }
}

// ---------------------------------------------------------------------------
// Response diff surface data (UE-337)
// ---------------------------------------------------------------------------

/// Flat, display-ready difference between two responses (`a` → `b`):
/// pre-formatted lines a TUI/desktop panel can render verbatim,
/// without walking the structured `core::http_env::ResponseDiff`
/// (which remains the programmatic form, returned by
/// `core::http_env::diff_responses`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResponseDiff {
    /// `"200 OK → 500 Internal Server Error"` — both sides always
    /// shown, reason phrase included when known.
    pub status_line: String,
    /// One line per header difference, in removed / added / changed
    /// order: `- Name: value`, `+ Name: value`,
    /// `~ Name: old → new`. Empty when headers match.
    pub header_changes: Vec<String>,
    /// Unified-style body lines prefixed `- ` (removed), `+ `
    /// (added), or `  ` (unchanged context). Empty when the bodies
    /// are identical — no context dump for an unchanged body.
    pub body_diff_lines: Vec<String>,
    /// `b`'s latency minus `a`'s, in milliseconds (negative when `b`
    /// was faster), saturated to the `i64` range.
    pub latency_delta_ms: i64,
}

impl ResponseDiff {
    /// Plain-text rendering for either surface: status and latency
    /// lines, then header changes and body-diff lines, with explicit
    /// `unchanged` notes for empty sections.
    pub fn render(&self) -> String {
        let mut out = format!(
            "status: {}\nlatency: {:+} ms\n",
            self.status_line, self.latency_delta_ms
        );
        if self.header_changes.is_empty() {
            out.push_str("headers: unchanged\n");
        } else {
            for line in &self.header_changes {
                out.push_str(line);
                out.push('\n');
            }
        }
        if self.body_diff_lines.is_empty() {
            out.push_str("body: unchanged\n");
        } else {
            for line in &self.body_diff_lines {
                out.push_str(line);
                out.push('\n');
            }
        }
        out
    }
}

/// Diff two executed responses into flat surface data. Built on
/// `core::http_env::diff_responses` (via its `diff_summary`), so
/// header comparison is case-insensitive by name and the body diff
/// is the same capped LCS line diff history diffing uses. History
/// entries (`core::http_env::Response`) diff through
/// `core::http_env::diff_summary` directly, same output type.
pub fn diff_summary(a: &HttpResponse, b: &HttpResponse) -> ResponseDiff {
    super::http_env::diff_summary(&env_response(a), &env_response(b))
}

/// Field-compatible view of an [`HttpResponse`] as the history/diff
/// layer's response type (request context left empty — the diff
/// does not use it).
fn env_response(resp: &HttpResponse) -> EnvResponse {
    EnvResponse {
        status: resp.status,
        status_text: resp.status_text.clone(),
        headers: resp.headers.clone(),
        body: resp.body.clone(),
        elapsed_ms: u64::try_from(resp.elapsed_ms).unwrap_or(u64::MAX),
        ..EnvResponse::default()
    }
}

// ---------------------------------------------------------------------------
// Execution (ureq, matching the rest of term-ed)
// ---------------------------------------------------------------------------

/// Execute one request.
///
/// - Validates first ([`HttpRequest::validate`]).
/// - 30-second global timeout; redirects followed (ureq default).
/// - `http_status_as_error(false)`: 4xx/5xx come back as responses.
/// - Body read is capped at [`MAX_BODY_BYTES`]; one extra byte is read
///   to detect (and flag) truncation exactly.
/// - Transport failures (DNS, connect, TLS, timeout, invalid header)
///   return `Err` with ureq's message.
///
/// Methods ureq models as bodyless (GET/DELETE/HEAD/OPTIONS) send a
/// body only when the request actually has one, via `force_send_body`.
pub fn execute(req: &HttpRequest) -> Result<HttpResponse, String> {
    req.validate()?;
    let method = req.method.to_ascii_uppercase();

    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(TIMEOUT))
        .build()
        .new_agent();

    let started = Instant::now();
    let response = match method.as_str() {
        "POST" => send_with_body(agent.post(&req.url), req),
        "PUT" => send_with_body(agent.put(&req.url), req),
        "PATCH" => send_with_body(agent.patch(&req.url), req),
        "GET" => send_without_body(agent.get(&req.url), req),
        "DELETE" => send_without_body(agent.delete(&req.url), req),
        "HEAD" => send_without_body(agent.head(&req.url), req),
        "OPTIONS" => send_without_body(agent.options(&req.url), req),
        _ => unreachable!("validate() restricts the method set"),
    }
    .map_err(|e| format!("{} {} failed: {e}", method, req.url))?;

    let status = response.status().as_u16();
    let status_text = response
        .status()
        .canonical_reason()
        .unwrap_or_default()
        .to_string();
    let headers: Vec<(String, String)> = response
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_string(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect();

    let mut bytes = Vec::new();
    response
        .into_body()
        .into_reader()
        .take((MAX_BODY_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("reading response body from {} failed: {e}", req.url))?;
    let truncated = bytes.len() > MAX_BODY_BYTES;
    if truncated {
        bytes.truncate(MAX_BODY_BYTES);
    }

    Ok(HttpResponse {
        status,
        status_text,
        headers,
        body: String::from_utf8_lossy(&bytes).into_owned(),
        elapsed_ms: started.elapsed().as_millis(),
        truncated,
    })
}

fn apply_headers<B>(
    mut builder: ureq::RequestBuilder<B>,
    req: &HttpRequest,
) -> ureq::RequestBuilder<B> {
    for (name, value) in &req.headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    builder
}

fn send_with_body(
    builder: ureq::RequestBuilder<ureq::typestate::WithBody>,
    req: &HttpRequest,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    apply_headers(builder, req).send(req.body.as_str())
}

fn send_without_body(
    builder: ureq::RequestBuilder<ureq::typestate::WithoutBody>,
    req: &HttpRequest,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    let builder = apply_headers(builder, req);
    if req.body.is_empty() {
        builder.call()
    } else {
        builder.force_send_body().send(req.body.as_str())
    }
}

// ---------------------------------------------------------------------------
// curl equivalent
// ---------------------------------------------------------------------------

/// POSIX single-quote escaping (same rule as the tasks core): safe
/// tokens bare, everything else single-quoted with `'\''` escapes.
fn shell_quote(token: &str) -> String {
    let safe = !token.is_empty()
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
    if safe {
        return token.to_string();
    }
    format!("'{}'", token.replace('\'', "'\\''"))
}

/// The curl command equivalent to this request, shell-quoted so it can
/// be pasted into a terminal or shared as-is:
///
/// ```text
/// curl -i --max-time 30 -X POST 'https://api.dev/users' \
///   -H 'Content-Type: application/json' --data-raw '{"name":"Ada"}'
/// ```
///
/// `-i` includes response headers (matching [`HttpResponse::render`]);
/// HEAD uses `--head` instead of `-X HEAD`; the body is sent with
/// `--data-raw` so `@file` bodies are never reinterpreted by curl.
pub fn curl_command(req: &HttpRequest) -> String {
    let method = req.method.to_ascii_uppercase();
    let mut parts: Vec<String> = vec![
        "curl".to_string(),
        "-i".to_string(),
        "--max-time".to_string(),
        TIMEOUT.as_secs().to_string(),
    ];
    if method == "HEAD" {
        parts.push("--head".to_string());
    } else {
        parts.push("-X".to_string());
        parts.push(method);
    }
    parts.push(shell_quote(&req.url));
    for (name, value) in &req.headers {
        parts.push("-H".to_string());
        parts.push(shell_quote(&format!("{name}: {value}")));
    }
    if !req.body.is_empty() {
        parts.push("--data-raw".to_string());
        parts.push(shell_quote(&req.body));
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multi_request_file_with_variables() {
        let text = "\
@baseUrl = https://api.example.com/v1
@token = secret-token
@auth = Bearer {{token}}

# A comment before the first request
### List users
GET {{baseUrl}}/users?limit=10
Authorization: {{auth}}
Accept: application/json

### Create user
POST {{baseUrl}}/users HTTP/1.1
Content-Type: application/json
Authorization: {{auth}}

{
  \"name\": \"Ada\",
  \"note\": \"# not a comment, inside the body\"
}

### Health check
{{baseUrl}}/health
";
        let requests = parse_http_file(text);
        assert_eq!(requests.len(), 3);

        let list = &requests[0];
        assert_eq!(list.name, "List users");
        assert_eq!(list.method, "GET");
        assert_eq!(list.url, "https://api.example.com/v1/users?limit=10");
        assert_eq!(list.header("authorization"), Some("Bearer secret-token"));
        assert_eq!(list.header("Accept"), Some("application/json"));
        assert_eq!(list.body, "");

        let create = &requests[1];
        assert_eq!(create.name, "Create user");
        assert_eq!(create.method, "POST");
        assert_eq!(create.url, "https://api.example.com/v1/users");
        assert!(create.body.contains("\"name\": \"Ada\""));
        assert!(create.body.contains("# not a comment"));
        assert!(!create.body.ends_with('\n'));

        let health = &requests[2];
        assert_eq!(health.method, "GET", "bare URL implies GET");
        assert_eq!(health.url, "https://api.example.com/v1/health");
    }

    #[test]
    fn variables_redefine_and_unknowns_stay() {
        let text = "\
@host = one.example.com
### first
GET https://{{host}}/a/{{missing}}

@host = two.example.com
### second
GET https://{{host}}/b
";
        let requests = parse_http_file(text);
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].url, "https://one.example.com/a/{{missing}}");
        assert_eq!(requests[1].url, "https://two.example.com/b");
    }

    #[test]
    fn comments_name_and_query_continuation() {
        let text = "\
// leading comment
# @name searchThings
GET https://api.example.com/search
    ?q=rust
    &page=2
Accept: text/plain
// comment between headers

body line one
// body comment kept verbatim
";
        let requests = parse_http_file(text);
        assert_eq!(requests.len(), 1);
        let req = &requests[0];
        assert_eq!(req.name, "searchThings");
        assert_eq!(req.display_name(), "searchThings");
        assert_eq!(req.url, "https://api.example.com/search?q=rust&page=2");
        assert_eq!(req.body, "body line one\n// body comment kept verbatim");
    }

    #[test]
    fn variable_only_blocks_produce_no_request() {
        let text = "@x = 1\n\n### only vars\n@y = 2\n";
        assert!(parse_http_file(text).is_empty());
        assert!(parse_http_file("").is_empty());
    }

    #[test]
    fn curl_command_quoting() {
        let req = HttpRequest {
            name: "create".into(),
            method: "POST".into(),
            url: "https://api.example.com/users?name=Ada Lovelace".into(),
            headers: vec![
                ("Content-Type".into(), "application/json".into()),
                ("X-Note".into(), "it's fine".into()),
            ],
            body: "{\"name\":\"Ada\"}".into(),
        };
        assert_eq!(
            curl_command(&req),
            "curl -i --max-time 30 -X POST \
             'https://api.example.com/users?name=Ada Lovelace' \
             -H 'Content-Type: application/json' \
             -H 'X-Note: it'\\''s fine' \
             --data-raw '{\"name\":\"Ada\"}'"
        );

        let head = HttpRequest {
            method: "HEAD".into(),
            url: "https://example.com/".into(),
            ..HttpRequest::default()
        };
        assert_eq!(
            curl_command(&head),
            "curl -i --max-time 30 --head https://example.com/"
        );
    }

    #[test]
    fn validate_rejects_bad_method_url_and_headers() {
        let ok = HttpRequest {
            method: "get".into(),
            url: "https://example.com/x".into(),
            ..HttpRequest::default()
        };
        assert!(ok.validate().is_ok());

        let bad_method = HttpRequest {
            method: "FETCH".into(),
            ..ok.clone()
        };
        assert!(bad_method.validate().unwrap_err().contains("method"));

        let bad_url = HttpRequest {
            method: "GET".into(),
            url: "ftp://example.com/x".into(),
            ..HttpRequest::default()
        };
        assert!(bad_url.validate().unwrap_err().contains("http"));

        let no_host = HttpRequest {
            method: "GET".into(),
            url: "https:///path".into(),
            ..HttpRequest::default()
        };
        assert!(no_host.validate().is_err());

        let bad_header = HttpRequest {
            headers: vec![("X-Bad".into(), "a\r\nInjected: 1".into())],
            ..ok.clone()
        };
        assert!(bad_header.validate().unwrap_err().contains("line break"));
    }

    #[test]
    fn response_summary_and_render_pretty_json() {
        let resp = HttpResponse {
            status: 201,
            status_text: "Created".into(),
            headers: vec![("content-type".into(), "application/json".into())],
            body: "{\"id\":7,\"ok\":true}".into(),
            elapsed_ms: 42,
            truncated: false,
        };
        assert!(resp.is_success());
        assert_eq!(resp.header("Content-Type"), Some("application/json"));
        assert_eq!(resp.summary(), "201 Created · 42 ms · 18 B");
        let rendered = resp.render();
        assert!(rendered.starts_with("201 Created · 42 ms · 18 B\n"));
        assert!(rendered.contains("content-type: application/json\n\n"));
        assert!(rendered.contains("{\n  \"id\": 7,\n  \"ok\": true\n}"));

        let plain = HttpResponse {
            status: 404,
            status_text: "Not Found".into(),
            body: "nope".into(),
            elapsed_ms: 3,
            truncated: true,
            ..HttpResponse::default()
        };
        assert!(!plain.is_success());
        assert!(plain.summary().contains("truncated"));
        assert!(plain.render().contains("nope"));
        assert!(plain.render().contains("body truncated at 2.0 MiB"));
    }

    #[test]
    fn render_caps_huge_bodies() {
        let resp = HttpResponse {
            status: 200,
            status_text: "OK".into(),
            body: "x".repeat(MAX_RENDER_BODY_BYTES + 5000),
            elapsed_ms: 1,
            ..HttpResponse::default()
        };
        let rendered = resp.render();
        assert!(rendered.contains("display truncated"));
        assert!(rendered.len() < MAX_RENDER_BODY_BYTES + 1000);
    }

    #[test]
    fn apply_environment_substitutes_and_reports_missing() {
        use crate::core::http_env::Env;
        let mut env = Env::new("dev");
        env.set("host", "localhost:3000");
        env.set("base", "http://{{host}}/api"); // nested reference
        env.set("token", "dev-token");
        env.set("loop_a", "{{loop_b}}");
        env.set("loop_b", "{{loop_a}}");
        let resolver = EnvResolver::from_layers(vec![env]);

        let req = HttpRequest {
            name: "create".into(),
            method: "POST".into(),
            url: "{{base}}/users/{{missing_id}}".into(),
            headers: vec![
                ("Authorization".into(), "Bearer {{token}}".into()),
                ("X-Trace".into(), "{{missing_id}}-{{loop_a}}".into()),
            ],
            body: "{\"host\":\"{{host}}\",\"ref\":\"{{also_missing}}\"}".into(),
        };
        let (resolved, missing) = apply_environment(&req, &resolver);
        assert_eq!(resolved.name, "create");
        assert_eq!(resolved.method, "POST");
        assert_eq!(
            resolved.url,
            "http://localhost:3000/api/users/{{missing_id}}"
        );
        assert_eq!(resolved.header("Authorization"), Some("Bearer dev-token"));
        // Unresolved references stay literal, exactly where they were.
        assert_eq!(
            resolved.header("X-Trace"),
            Some("{{missing_id}}-{{loop_a}}")
        );
        assert_eq!(
            resolved.body,
            "{\"host\":\"localhost:3000\",\"ref\":\"{{also_missing}}\"}"
        );
        // Deduplicated, first-appearance order; cycles reported too.
        assert_eq!(
            missing,
            vec![
                "missing_id".to_string(),
                "loop_a".to_string(),
                "also_missing".to_string()
            ]
        );
        // Input untouched.
        assert_eq!(req.url, "{{base}}/users/{{missing_id}}");

        // Fully resolved request reports nothing missing.
        let clean = HttpRequest {
            method: "GET".into(),
            url: "{{base}}/health".into(),
            ..HttpRequest::default()
        };
        let (resolved, missing) = apply_environment(&clean, &resolver);
        assert_eq!(resolved.url, "http://localhost:3000/api/health");
        assert!(missing.is_empty());
    }

    #[test]
    fn parse_and_resolve_layers_file_vars_over_environment() {
        use crate::core::http_env::Env;
        let mut env = Env::new("prod");
        env.set("host", "env.example.com");
        env.set("token", "env-token");
        let resolver = EnvResolver::from_layers(vec![env]);
        let text = "\
@host = file.example.com
### list
GET https://{{host}}/users
Authorization: Bearer {{token}}
";
        // @variable wins where defined; environment fills the rest.
        let requests = parse_and_resolve(text, Some(&resolver));
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].url, "https://file.example.com/users");
        assert_eq!(
            requests[0].header("Authorization"),
            Some("Bearer env-token")
        );
        // No resolver: exactly parse_http_file, placeholders literal.
        let requests = parse_and_resolve(text, None);
        assert_eq!(requests[0].url, "https://file.example.com/users");
        assert_eq!(
            requests[0].header("Authorization"),
            Some("Bearer {{token}}")
        );
    }

    #[test]
    fn diff_summary_flattens_status_headers_body_latency() {
        let a = HttpResponse {
            status: 200,
            status_text: "OK".into(),
            headers: vec![
                ("Content-Type".into(), "application/json".into()),
                ("X-Request-Id".into(), "abc".into()),
            ],
            body: "line1\noriginal\nline3".into(),
            elapsed_ms: 900,
            truncated: false,
        };
        let b = HttpResponse {
            status: 500,
            status_text: "Internal Server Error".into(),
            headers: vec![
                ("Content-Type".into(), "text/html".into()),
                ("Retry-After".into(), "30".into()),
            ],
            body: "line1\nchanged\nline3".into(),
            elapsed_ms: 250,
            truncated: false,
        };
        let diff = diff_summary(&a, &b);
        assert_eq!(diff.status_line, "200 OK → 500 Internal Server Error");
        assert_eq!(
            diff.header_changes,
            vec![
                "- X-Request-Id: abc".to_string(),
                "+ Retry-After: 30".to_string(),
                "~ Content-Type: application/json → text/html".to_string(),
            ]
        );
        assert_eq!(
            diff.body_diff_lines,
            vec![
                "  line1".to_string(),
                "- original".to_string(),
                "+ changed".to_string(),
                "  line3".to_string(),
            ]
        );
        assert_eq!(diff.latency_delta_ms, -650);
        let rendered = diff.render();
        assert!(rendered.contains("status: 200 OK → 500"), "{rendered}");
        assert!(rendered.contains("latency: -650 ms"), "{rendered}");
        assert!(rendered.contains("+ changed"), "{rendered}");

        // Identical responses: no header/body lines, zero delta.
        let same = diff_summary(&a, &a.clone());
        assert_eq!(same.status_line, "200 OK → 200 OK");
        assert!(same.header_changes.is_empty());
        assert!(same.body_diff_lines.is_empty());
        assert_eq!(same.latency_delta_ms, 0);
        assert!(same.render().contains("body: unchanged"));
    }
}

// ---------------------------------------------------------------------------
// UE-290 (round 40): request-body file references.
// REST Client format: a body consisting of a single line
// `< ./payload.json` (optionally `<@utf-8 ./payload.json`) means "send
// this file's contents". Parsing has no base directory, so resolution
// is a separate step the caller runs with the .http file's directory
// before `execute`/`curl_command`. Missing/oversized/non-UTF-8 files
// are honest errors — the literal `< path` text is never sent.
// ---------------------------------------------------------------------------

/// If `body` is a body-file reference, the referenced path as written.
/// Only a body that is exactly one `< path` line counts; a `<` inside
/// a larger body (XML, comparisons) is ordinary body text.
pub fn body_file_ref(body: &str) -> Option<String> {
    let line = body.trim();
    if line.contains('\n') {
        return None;
    }
    let rest = line.strip_prefix('<')?.trim();
    // `<@utf-8 path` encoding marker; other encodings are rejected by
    // resolve_body_file_ref rather than silently mis-decoded.
    let rest = if let Some(enc_and_path) = rest.strip_prefix('@') {
        let (enc, path) = enc_and_path.split_once(char::is_whitespace)?;
        if !enc.eq_ignore_ascii_case("utf-8") && !enc.eq_ignore_ascii_case("utf8") {
            return Some(format!("\0unsupported-encoding:{enc}"));
        }
        path.trim()
    } else {
        rest
    };
    if rest.is_empty() {
        None
    } else {
        Some(rest.to_string())
    }
}

/// Resolve a body-file reference against `base_dir` (the directory of
/// the `.http` file). Requests without a reference pass through
/// unchanged. The file is capped at [`MAX_BODY_BYTES`]; relative
/// paths resolve under `base_dir`, absolute paths are used as-is.
pub fn resolve_body_file_ref(
    req: &HttpRequest,
    base_dir: &std::path::Path,
) -> Result<HttpRequest, String> {
    let Some(reference) = body_file_ref(&req.body) else {
        return Ok(req.clone());
    };
    if let Some(enc) = reference.strip_prefix("\0unsupported-encoding:") {
        return Err(format!(
            "body file encoding {enc:?} is not supported (utf-8 only)"
        ));
    }
    let path = {
        let p = std::path::Path::new(&reference);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            base_dir.join(p)
        }
    };
    let meta = std::fs::metadata(&path)
        .map_err(|e| format!("body file {}: {e}", path.display()))?;
    if meta.len() > MAX_BODY_BYTES as u64 {
        return Err(format!(
            "body file {} is {} bytes, over the {}-byte cap",
            path.display(),
            meta.len(),
            MAX_BODY_BYTES
        ));
    }
    let bytes = std::fs::read(&path)
        .map_err(|e| format!("body file {}: {e}", path.display()))?;
    let body = String::from_utf8(bytes).map_err(|_| {
        format!("body file {} is not valid UTF-8", path.display())
    })?;
    let mut resolved = req.clone();
    resolved.body = body;
    Ok(resolved)
}

#[cfg(test)]
mod tests_r40_body_file {
    use super::*;

    fn req(body: &str) -> HttpRequest {
        HttpRequest {
            name: String::new(),
            method: "POST".to_string(),
            url: "https://api.example.com/x".to_string(),
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body: body.to_string(),
        }
    }

    #[test]
    fn body_file_ref_recognition() {
        assert_eq!(body_file_ref("< ./payload.json").as_deref(), Some("./payload.json"));
        assert_eq!(
            body_file_ref("<@utf-8 ./payload.json").as_deref(),
            Some("./payload.json")
        );
        assert_eq!(body_file_ref("<root><a/></root>"), None, "XML body is not a ref");
        assert_eq!(body_file_ref("{\"a\": 1 < 2}"), None);
        assert_eq!(body_file_ref("< a.json\nextra"), None, "multi-line is not a ref");
        assert_eq!(body_file_ref(""), None);
    }

    #[test]
    fn body_file_resolves_against_base_dir_and_feeds_curl() {
        let dir =
            std::env::temp_dir().join(format!("termed-http-r40-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("payload.json"), "{\"name\":\"Ada\"}").unwrap();

        let resolved = resolve_body_file_ref(&req("< ./payload.json"), &dir).unwrap();
        assert_eq!(resolved.body, "{\"name\":\"Ada\"}");
        // copy-as-curl of the resolved request carries the real body,
        // never the `< path` reference text.
        let curl = curl_command(&resolved);
        assert!(curl.contains("--data-raw"));
        assert!(curl.contains("Ada"));
        assert!(!curl.contains("payload.json"));

        // No reference: unchanged. Missing file: honest error.
        assert_eq!(
            resolve_body_file_ref(&req("{}"), &dir).unwrap().body,
            "{}"
        );
        let err = resolve_body_file_ref(&req("< ./missing.json"), &dir).unwrap_err();
        assert!(err.contains("missing.json"), "{err}");
        assert!(resolve_body_file_ref(&req("<@latin1 ./payload.json"), &dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn execute_caps_and_timeout_constants_are_the_documented_ones() {
        // UE-290 verification: execute() uses TIMEOUT as the ureq
        // global timeout and caps bodies at MAX_BODY_BYTES (see its
        // body); pin the values so a silent change is a test failure.
        assert_eq!(TIMEOUT, std::time::Duration::from_secs(30));
        assert_eq!(MAX_BODY_BYTES, 2 * 1024 * 1024);
        // curl equivalent advertises the same timeout.
        assert!(curl_command(&req("")).contains("--max-time 30"));
    }
}
