//! HTTP client depth: environments, response history, assertions, and
//! response diffing — the layer around `core::http_client` that turns
//! "send one request" into a real API-testing workflow, shared by the
//! TUI and the desktop UI.
//!
//! - **Environments**: [`parse_dotenv`] reads `.env` files;
//!   [`parse_json_envs`] reads REST-Client-style JSON environment
//!   files (`{"dev": {"host": ...}, "prod": {...}, "$shared": {...}}`).
//!   [`EnvResolver`] stacks environments with explicit precedence and
//!   resolves `{{variable}}` templates (the same syntax `.http` files
//!   use), including variables that reference other variables, with
//!   cycle detection and a missing-variable report instead of silent
//!   blanks.
//! - **History**: [`HistoryStore`] is a bounded, searchable store of
//!   past [`Response`]s with a tab-separated line format
//!   ([`HistoryStore::to_lines`] / [`HistoryStore::from_lines`]) for
//!   persistence across sessions.
//! - **Assertions**: a small line DSL — `status == 200`,
//!   `header Content-Type contains json`, `json $.data.id == 42`,
//!   `body contains ok`, `latency < 500ms` — parsed by
//!   [`parse_assertions`] and evaluated against a response by
//!   [`evaluate_all`], each result carrying a human-readable detail.
//! - **Diff**: [`diff_responses`] compares two responses (status,
//!   latency, headers added/removed/changed, and an LCS line diff of
//!   the bodies) and renders a unified-style text view;
//!   [`diff_summary`] (UE-337) flattens the same comparison into
//!   display-ready lines (`super::http_client::ResponseDiff`) for
//!   either surface.
//!
//! This module is deliberately standalone: it defines its own
//! [`Response`] (field-compatible with `http_client::HttpResponse`,
//! plus method/url/timestamp for history) so it can be wired in
//! without a dependency cycle. The only external crate used is
//! `serde_json`, already used by the HTTP client for pretty-printing.

use std::collections::BTreeMap;

// ---------------------------------------------------------------------------
// Environments
// ---------------------------------------------------------------------------

/// One named set of variables (a `.env` file, or one entry of a JSON
/// environments file).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Env {
    pub name: String,
    pub vars: BTreeMap<String, String>,
}

impl Env {
    pub fn new(name: impl Into<String>) -> Self {
        Env {
            name: name.into(),
            vars: BTreeMap::new(),
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.vars.get(key).map(String::as_str)
    }

    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.vars.insert(key.into(), value.into());
    }

    /// A copy of this env with `over`'s variables winning on conflict.
    /// The result carries `over`'s name (the more specific env).
    pub fn merged(&self, over: &Env) -> Env {
        let mut out = self.clone();
        out.name = over.name.clone();
        for (key, value) in &over.vars {
            out.vars.insert(key.clone(), value.clone());
        }
        out
    }
}

/// Valid variable names for `.env` keys and `{{templates}}`:
/// letters, digits, `_`, `-`, `.`, not starting with a digit.
fn valid_var_name(name: &str) -> bool {
    !name.is_empty()
        && !name.chars().next().map_or(false, |c| c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Parse `.env` text into an [`Env`] named `name`.
///
/// Supported, matching common dotenv behavior: blank lines and `#`
/// comments, an optional `export ` prefix, `KEY=value` with optional
/// spaces around `=`, double-quoted values with `\n`/`\t`/`\"`/`\\`
/// escapes, single-quoted literal values, and unquoted values with a
/// trailing ` #comment` stripped. A malformed line is an error naming
/// the line — a typo'd env file must not silently drop a variable.
pub fn parse_dotenv(name: &str, text: &str) -> Result<Env, String> {
    let mut env = Env::new(name);
    for (index, raw_line) in text.lines().enumerate() {
        let lineno = index + 1;
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line
            .strip_prefix("export ")
            .map(str::trim_start)
            .unwrap_or(line);
        let Some(eq) = line.find('=') else {
            return Err(format!("line {lineno}: expected KEY=value, got {line:?}"));
        };
        let key = line[..eq].trim();
        if !valid_var_name(key) {
            return Err(format!("line {lineno}: invalid variable name {key:?}"));
        }
        let raw_value = line[eq + 1..].trim();
        let value = if let Some(rest) = raw_value.strip_prefix('"') {
            // Double-quoted: process escapes up to the closing quote.
            let mut out = String::new();
            let mut chars = rest.chars();
            let mut closed = false;
            while let Some(c) = chars.next() {
                match c {
                    '"' => {
                        closed = true;
                        break;
                    }
                    '\\' => match chars.next() {
                        Some('n') => out.push('\n'),
                        Some('t') => out.push('\t'),
                        Some('r') => out.push('\r'),
                        Some(other) => out.push(other),
                        None => out.push('\\'),
                    },
                    _ => out.push(c),
                }
            }
            if !closed {
                return Err(format!("line {lineno}: unterminated double-quoted value"));
            }
            out
        } else if let Some(rest) = raw_value.strip_prefix('\'') {
            match rest.find('\'') {
                Some(end) => rest[..end].to_string(),
                None => return Err(format!("line {lineno}: unterminated single-quoted value")),
            }
        } else {
            // Unquoted: strip a trailing ` #comment`.
            let value = match raw_value.find(" #") {
                Some(at) => raw_value[..at].trim_end(),
                None => raw_value,
            };
            value.to_string()
        };
        env.vars.insert(key.to_string(), value);
    }
    Ok(env)
}

/// Stringify one JSON env value: strings verbatim, numbers/booleans
/// in their JSON spelling, objects/arrays as compact JSON. `null`
/// yields `None` (the variable is simply absent).
fn json_env_value(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        other => Some(other.to_string()),
    }
}

/// Parse a JSON environments file.
///
/// Two shapes are accepted:
/// - Multi-environment: `{"dev": {"host": "..."}, "prod": {...}}` —
///   one [`Env`] per top-level key whose value is an object. A
///   `"$shared"` object is merged *under* every environment (its
///   variables are defaults each env can override) and is not itself
///   returned as an environment.
/// - Flat: `{"host": "...", "port": 8080}` — all values scalar,
///   returned as a single env named `"default"`.
///
/// Scalar values alongside environment objects in the multi shape are
/// treated as shared defaults, like `$shared`.
pub fn parse_json_envs(text: &str) -> Result<Vec<Env>, String> {
    let root: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
    let obj = root
        .as_object()
        .ok_or_else(|| "environments file must be a JSON object".to_string())?;

    let has_env_objects = obj.values().any(|v| v.is_object());
    if !has_env_objects {
        let mut env = Env::new("default");
        for (key, value) in obj {
            if let Some(s) = json_env_value(value) {
                env.vars.insert(key.clone(), s);
            }
        }
        return Ok(vec![env]);
    }

    let mut shared = Env::new("$shared");
    let mut envs: Vec<Env> = Vec::new();
    for (key, value) in obj {
        match value.as_object() {
            Some(vars) if key == "$shared" => {
                for (k, v) in vars {
                    if let Some(s) = json_env_value(v) {
                        shared.vars.insert(k.clone(), s);
                    }
                }
            }
            Some(vars) => {
                let mut env = Env::new(key.clone());
                for (k, v) in vars {
                    if let Some(s) = json_env_value(v) {
                        env.vars.insert(k.clone(), s);
                    }
                }
                envs.push(env);
            }
            None => {
                // Scalar next to env objects: a shared default.
                if let Some(s) = json_env_value(value) {
                    shared.vars.insert(key.clone(), s);
                }
            }
        }
    }
    // Deterministic order regardless of JSON key order in the file.
    envs.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(envs.into_iter().map(|env| shared.merged(&env)).collect())
}

/// The outcome of resolving a `{{template}}`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvedTemplate {
    /// Template with every resolvable variable substituted. Missing
    /// or cyclic variables are left in place as `{{name}}` so the
    /// user sees exactly what failed.
    pub text: String,
    /// Variable names with no value in any layer (deduplicated, in
    /// first-appearance order).
    pub missing: Vec<String>,
    /// Variable names caught in a reference cycle (`a = {{b}}`,
    /// `b = {{a}}`), deduplicated.
    pub cycles: Vec<String>,
}

impl ResolvedTemplate {
    pub fn is_complete(&self) -> bool {
        self.missing.is_empty() && self.cycles.is_empty()
    }
}

/// Variable names referenced by a template, deduplicated in
/// first-appearance order. `{{ name }}` with inner spaces counts.
pub fn template_variables(template: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        let after = &rest[open + 2..];
        let Some(close) = after.find("}}") else { break };
        let name = after[..close].trim();
        if valid_var_name(name) && !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
        rest = &after[close + 2..];
    }
    out
}

/// A stack of environments with explicit precedence, plus per-request
/// overrides.
///
/// Precedence, highest first:
/// 1. overrides set with [`EnvResolver::set_override`]
/// 2. layers pushed later (the last [`EnvResolver::push_layer`] wins)
/// 3. layers pushed earlier
///
/// Typical stack: `$shared`/`.env` defaults first, the selected named
/// environment next, request-local `@variables` as overrides.
#[derive(Debug, Clone, Default)]
pub struct EnvResolver {
    layers: Vec<Env>,
    overrides: BTreeMap<String, String>,
}

impl EnvResolver {
    pub fn new() -> Self {
        EnvResolver::default()
    }

    /// Resolver over `layers` in push order (later wins).
    pub fn from_layers(layers: Vec<Env>) -> Self {
        EnvResolver {
            layers,
            overrides: BTreeMap::new(),
        }
    }

    pub fn push_layer(&mut self, env: Env) {
        self.layers.push(env);
    }

    pub fn set_override(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.overrides.insert(key.into(), value.into());
    }

    pub fn clear_overrides(&mut self) {
        self.overrides.clear();
    }

    pub fn layer_names(&self) -> Vec<&str> {
        self.layers.iter().map(|e| e.name.as_str()).collect()
    }

    /// The raw (unexpanded) value of `name` by precedence.
    pub fn get(&self, name: &str) -> Option<&str> {
        if let Some(value) = self.overrides.get(name) {
            return Some(value.as_str());
        }
        self.layers.iter().rev().find_map(|env| env.get(name))
    }

    /// Every variable name visible through the stack, sorted.
    pub fn visible_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for env in &self.layers {
            for key in env.vars.keys() {
                if !names.contains(key) {
                    names.push(key.clone());
                }
            }
        }
        for key in self.overrides.keys() {
            if !names.contains(key) {
                names.push(key.clone());
            }
        }
        names.sort();
        names
    }

    /// The fully expanded value of one variable (its value may itself
    /// contain `{{references}}`). `None` when undefined or cyclic.
    pub fn resolve_value(&self, name: &str) -> Option<String> {
        let mut report = ResolvedTemplate::default();
        let mut stack: Vec<String> = Vec::new();
        self.expand_variable(name, &mut stack, &mut report)
    }

    /// Substitute every `{{variable}}` in `template`, expanding
    /// nested references recursively. Unresolvable references stay
    /// literal and are reported in the result — never silently
    /// blanked, because a blank host/token fails far from the cause.
    pub fn resolve_template(&self, template: &str) -> ResolvedTemplate {
        let mut report = ResolvedTemplate::default();
        let mut stack: Vec<String> = Vec::new();
        report.text = self.expand_text(template, &mut stack, &mut report);
        report
    }

    fn expand_variable(
        &self,
        name: &str,
        stack: &mut Vec<String>,
        report: &mut ResolvedTemplate,
    ) -> Option<String> {
        if stack.iter().any(|n| n == name) {
            if !report.cycles.iter().any(|n| n == name) {
                report.cycles.push(name.to_string());
            }
            return None;
        }
        let raw = match self.get(name) {
            Some(value) => value.to_string(),
            None => {
                if !report.missing.iter().any(|n| n == name) {
                    report.missing.push(name.to_string());
                }
                return None;
            }
        };
        stack.push(name.to_string());
        let expanded = self.expand_text(&raw, stack, report);
        stack.pop();
        Some(expanded)
    }

    fn expand_text(
        &self,
        text: &str,
        stack: &mut Vec<String>,
        report: &mut ResolvedTemplate,
    ) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        loop {
            let Some(open) = rest.find("{{") else {
                out.push_str(rest);
                break;
            };
            let after = &rest[open + 2..];
            let Some(close) = after.find("}}") else {
                // Unterminated `{{`: literal text, left as-is.
                out.push_str(rest);
                break;
            };
            let name = after[..close].trim();
            if !valid_var_name(name) {
                // Not a variable reference (e.g. `{{$dotenv ...}}`
                // dynamic syntax this module does not evaluate):
                // copy through verbatim.
                out.push_str(&rest[..open + 2 + close + 2]);
                rest = &after[close + 2..];
                continue;
            }
            out.push_str(&rest[..open]);
            match self.expand_variable(name, stack, report) {
                Some(value) => out.push_str(&value),
                None => {
                    out.push_str("{{");
                    out.push_str(name);
                    out.push_str("}}");
                }
            }
            rest = &after[close + 2..];
        }
        out
    }
}

/// A set of named environments with one *selected* (UE-317): the
/// selection is what substitution uses. Surfaces hold an `EnvSet`
/// (built from `.env` + JSON env files), call [`EnvSet::select`] from
/// the picker, and resolve templates/requests through
/// [`EnvSet::resolver`] / [`EnvSet::resolve_template`] — the selected
/// environment is applied by construction, not re-derived (and
/// possibly dropped) at each call site.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvSet {
    envs: Vec<Env>,
    selected: Option<String>,
}

impl EnvSet {
    /// Build from parsed environments (e.g. [`parse_json_envs`]
    /// output, whose `$shared` layer is already merged in, plus an
    /// optional `.env` env). Nothing is selected initially.
    pub fn new(envs: Vec<Env>) -> Self {
        EnvSet {
            envs,
            selected: None,
        }
    }

    /// Environment names in declaration order, for pickers.
    pub fn names(&self) -> Vec<&str> {
        self.envs.iter().map(|e| e.name.as_str()).collect()
    }

    /// The selected environment name, if any.
    pub fn selected_name(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// Select an environment by name. `None`/empty clears the
    /// selection (substitution then has no environment layer).
    /// Returns false — selection unchanged — for an unknown name,
    /// so a stale persisted name cannot silently select nothing.
    pub fn select(&mut self, name: Option<&str>) -> bool {
        match name.map(str::trim).filter(|n| !n.is_empty()) {
            None => {
                self.selected = None;
                true
            }
            Some(name) if self.envs.iter().any(|e| e.name == name) => {
                self.selected = Some(name.to_string());
                true
            }
            Some(_) => false,
        }
    }

    /// The selected environment, if any.
    pub fn selected(&self) -> Option<&Env> {
        let name = self.selected.as_deref()?;
        self.envs.iter().find(|e| e.name == name)
    }

    /// Resolver with the selected environment as its layer (empty
    /// resolver when nothing is selected). This is the substitution
    /// entry point request sending should use.
    pub fn resolver(&self) -> EnvResolver {
        match self.selected() {
            Some(env) => EnvResolver::from_layers(vec![env.clone()]),
            None => EnvResolver::new(),
        }
    }

    /// Substitute `{{variables}}` using the selected environment.
    pub fn resolve_template(&self, template: &str) -> ResolvedTemplate {
        self.resolver().resolve_template(template)
    }
}

// ---------------------------------------------------------------------------
// Responses and history
// ---------------------------------------------------------------------------

/// One executed HTTP response, with the request context history and
/// diffing need. Field-compatible with `http_client::HttpResponse`
/// (status/status_text/headers/body/elapsed) plus method, url, name,
/// and timestamp.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Response {
    /// Request name from the `.http` file, if any.
    pub name: String,
    pub method: String,
    pub url: String,
    pub status: u16,
    pub status_text: String,
    /// Headers in wire order.
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub elapsed_ms: u64,
    /// Caller-clock milliseconds when the response completed.
    pub timestamp_ms: u64,
}

impl Response {
    pub fn new(method: impl Into<String>, url: impl Into<String>, status: u16) -> Self {
        Response {
            method: method.into(),
            url: url.into(),
            status,
            ..Response::default()
        }
    }

    /// Value of the first header with this name (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// Status class digit: 2 for 2xx, 4 for 4xx, …
    pub fn status_class(&self) -> u16 {
        self.status / 100
    }

    /// One-line label for history lists:
    /// `GET https://… → 200 OK · 123 ms`.
    pub fn summary(&self) -> String {
        let mut out = format!("{} {} → {}", self.method, self.url, self.status);
        if !self.status_text.is_empty() {
            out.push(' ');
            out.push_str(&self.status_text);
        }
        out.push_str(&format!(" · {} ms", self.elapsed_ms));
        out
    }

    /// Full display text: summary, headers, blank line, body
    /// (pretty-printed when it parses as JSON).
    pub fn render(&self) -> String {
        let mut out = self.summary();
        out.push('\n');
        for (name, value) in &self.headers {
            out.push_str(&format!("{name}: {value}\n"));
        }
        out.push('\n');
        let trimmed = self.body.trim();
        if !trimmed.is_empty() {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
                if let Ok(pretty) = serde_json::to_string_pretty(&value) {
                    out.push_str(&pretty);
                    return out;
                }
            }
        }
        out.push_str(&self.body);
        out
    }
}

/// Default bound on retained history entries.
pub const DEFAULT_HISTORY_CAPACITY: usize = 200;

/// Aggregate counts over a [`HistoryStore`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HistoryStats {
    pub total: usize,
    pub success: usize,
    pub redirect: usize,
    pub client_error: usize,
    pub server_error: usize,
    pub avg_latency_ms: u64,
}

/// Bounded store of past responses, oldest evicted first. Entries are
/// kept oldest→newest internally; list/search APIs present
/// newest-first, the order a history panel wants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryStore {
    entries: Vec<Response>,
    capacity: usize,
}

impl Default for HistoryStore {
    fn default() -> Self {
        HistoryStore::new()
    }
}

impl HistoryStore {
    pub fn new() -> Self {
        HistoryStore::with_capacity(DEFAULT_HISTORY_CAPACITY)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        HistoryStore {
            entries: Vec::new(),
            capacity: capacity.max(1),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Record a response, evicting oldest entries past capacity.
    /// Returns how many entries were evicted.
    pub fn push(&mut self, response: Response) -> usize {
        self.entries.push(response);
        let mut evicted = 0;
        while self.entries.len() > self.capacity {
            self.entries.remove(0);
            evicted += 1;
        }
        evicted
    }

    pub fn latest(&self) -> Option<&Response> {
        self.entries.last()
    }

    /// Entry by newest-first index (0 = most recent).
    pub fn get_from_newest(&self, index: usize) -> Option<&Response> {
        self.entries.iter().rev().nth(index)
    }

    /// All entries, newest first.
    pub fn iter_newest(&self) -> impl Iterator<Item = &Response> {
        self.entries.iter().rev()
    }

    /// Case-insensitive substring search over name, method, URL,
    /// status, and body. Newest first. An empty query matches all.
    pub fn search(&self, query: &str) -> Vec<&Response> {
        let needle = query.to_ascii_lowercase();
        self.iter_newest()
            .filter(|r| {
                needle.is_empty()
                    || r.name.to_ascii_lowercase().contains(&needle)
                    || r.method.to_ascii_lowercase().contains(&needle)
                    || r.url.to_ascii_lowercase().contains(&needle)
                    || r.status.to_string().contains(&needle)
                    || r.body.to_ascii_lowercase().contains(&needle)
            })
            .collect()
    }

    /// Entries whose status is in class `class` (2, 3, 4, 5).
    /// Newest first.
    pub fn filter_by_status_class(&self, class: u16) -> Vec<&Response> {
        self.iter_newest()
            .filter(|r| r.status_class() == class)
            .collect()
    }

    pub fn stats(&self) -> HistoryStats {
        let mut stats = HistoryStats {
            total: self.entries.len(),
            ..HistoryStats::default()
        };
        let mut latency_sum: u64 = 0;
        for entry in &self.entries {
            match entry.status_class() {
                2 => stats.success += 1,
                3 => stats.redirect += 1,
                4 => stats.client_error += 1,
                5 => stats.server_error += 1,
                _ => {}
            }
            latency_sum = latency_sum.saturating_add(entry.elapsed_ms);
        }
        if stats.total > 0 {
            stats.avg_latency_ms = latency_sum / stats.total as u64;
        }
        stats
    }

    /// Serialize to the persistence line format (tab-separated,
    /// fields escaped as `\\`, `\t`, `\n`, `\r`), oldest first:
    ///
    /// ```text
    /// entry\t<timestamp-ms>\t<elapsed-ms>\t<status>\t<method>\t<url>\t<name>\t<status-text>
    /// header\t<name>\t<value>          (zero or more, after its entry)
    /// body\t<escaped body>             (exactly one, after headers)
    /// end
    /// ```
    pub fn to_lines(&self) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            out.push_str(&format!(
                "entry\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                entry.timestamp_ms,
                entry.elapsed_ms,
                entry.status,
                escape_field(&entry.method),
                escape_field(&entry.url),
                escape_field(&entry.name),
                escape_field(&entry.status_text),
            ));
            for (name, value) in &entry.headers {
                out.push_str(&format!(
                    "header\t{}\t{}\n",
                    escape_field(name),
                    escape_field(value)
                ));
            }
            out.push_str(&format!("body\t{}\n", escape_field(&entry.body)));
            out.push_str("end\n");
        }
        out
    }

    /// Parse [`HistoryStore::to_lines`] output into a store with the
    /// given capacity (oldest entries beyond capacity are dropped,
    /// as if pushed). Malformed records error with the line number
    /// rather than silently losing history.
    pub fn from_lines(text: &str, capacity: usize) -> Result<HistoryStore, String> {
        let mut store = HistoryStore::with_capacity(capacity);
        let mut current: Option<Response> = None;
        for (index, line) in text.lines().enumerate() {
            let lineno = index + 1;
            if line.trim().is_empty() {
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            let err = |what: String| format!("line {lineno}: {what}");
            match fields.first().copied() {
                Some("entry") => {
                    if current.is_some() {
                        return Err(err("entry started before previous 'end'".into()));
                    }
                    if fields.len() != 8 {
                        return Err(err("entry record needs 8 fields".into()));
                    }
                    let parse_u64 = |i: usize, what: &str| -> Result<u64, String> {
                        fields[i]
                            .parse::<u64>()
                            .map_err(|_| err(format!("bad {what}: {:?}", fields[i])))
                    };
                    current = Some(Response {
                        timestamp_ms: parse_u64(1, "timestamp")?,
                        elapsed_ms: parse_u64(2, "elapsed")?,
                        status: parse_u64(3, "status")? as u16,
                        method: unescape_field(fields[4]),
                        url: unescape_field(fields[5]),
                        name: unescape_field(fields[6]),
                        status_text: unescape_field(fields[7]),
                        headers: Vec::new(),
                        body: String::new(),
                    });
                }
                Some("header") => {
                    if fields.len() != 3 {
                        return Err(err("header record needs 3 fields".into()));
                    }
                    let entry = current
                        .as_mut()
                        .ok_or_else(|| err("header outside an entry".into()))?;
                    entry
                        .headers
                        .push((unescape_field(fields[1]), unescape_field(fields[2])));
                }
                Some("body") => {
                    if fields.len() != 2 {
                        return Err(err("body record needs 2 fields".into()));
                    }
                    let entry = current
                        .as_mut()
                        .ok_or_else(|| err("body outside an entry".into()))?;
                    entry.body = unescape_field(fields[1]);
                }
                Some("end") => {
                    let entry = current
                        .take()
                        .ok_or_else(|| err("'end' without an entry".into()))?;
                    store.push(entry);
                }
                _ => return Err(err(format!("unknown record: {:?}", fields[0]))),
            }
        }
        if current.is_some() {
            return Err("truncated history: last entry has no 'end'".to_string());
        }
        Ok(store)
    }
}

fn escape_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(c),
        }
    }
    out
}

fn unescape_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Assertions DSL
// ---------------------------------------------------------------------------

/// One parsed assertion. Construct via [`parse_assertions`] or
/// directly; evaluate with [`Assertion::evaluate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Assertion {
    StatusEq(u16),
    StatusNe(u16),
    StatusLt(u16),
    StatusLe(u16),
    StatusGt(u16),
    StatusGe(u16),
    HeaderExists(String),
    HeaderContains {
        name: String,
        needle: String,
    },
    HeaderEq {
        name: String,
        value: String,
    },
    /// JSON path present (and not `null` … no: present at all; a
    /// present `null` exists). Body must parse as JSON.
    JsonExists {
        path: String,
    },
    /// JSON path equals a literal: numbers, `true`/`false`/`null`,
    /// `"quoted strings"`, or a bare word compared as a string.
    JsonEq {
        path: String,
        expected: String,
    },
    /// JSON path's string form contains the needle (string values
    /// directly; other values via compact JSON).
    JsonContains {
        path: String,
        needle: String,
    },
    BodyContains(String),
    BodyNotContains(String),
    LatencyLt(u64),
    LatencyLe(u64),
}

/// The result of evaluating one [`Assertion`] against a response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssertionResult {
    /// Canonical DSL text of the assertion ([`Assertion::describe`]).
    pub assertion: String,
    pub passed: bool,
    /// What was actually observed, e.g. `status was 500`.
    pub detail: String,
}

impl Assertion {
    /// Canonical DSL spelling; `parse_assertion(&a.describe())`
    /// round-trips for assertions produced by the parser.
    pub fn describe(&self) -> String {
        match self {
            Assertion::StatusEq(n) => format!("status == {n}"),
            Assertion::StatusNe(n) => format!("status != {n}"),
            Assertion::StatusLt(n) => format!("status < {n}"),
            Assertion::StatusLe(n) => format!("status <= {n}"),
            Assertion::StatusGt(n) => format!("status > {n}"),
            Assertion::StatusGe(n) => format!("status >= {n}"),
            Assertion::HeaderExists(name) => format!("header {name} exists"),
            Assertion::HeaderContains { name, needle } => {
                format!("header {name} contains {needle}")
            }
            Assertion::HeaderEq { name, value } => format!("header {name} == {value}"),
            Assertion::JsonExists { path } => format!("json {path} exists"),
            Assertion::JsonEq { path, expected } => format!("json {path} == {expected}"),
            Assertion::JsonContains { path, needle } => {
                format!("json {path} contains {needle}")
            }
            Assertion::BodyContains(needle) => format!("body contains {needle}"),
            Assertion::BodyNotContains(needle) => {
                format!("body not contains {needle}")
            }
            Assertion::LatencyLt(ms) => format!("latency < {ms}ms"),
            Assertion::LatencyLe(ms) => format!("latency <= {ms}ms"),
        }
    }

    pub fn evaluate(&self, response: &Response) -> AssertionResult {
        let (passed, detail) = match self {
            Assertion::StatusEq(n) => (
                response.status == *n,
                format!("status was {}", response.status),
            ),
            Assertion::StatusNe(n) => (
                response.status != *n,
                format!("status was {}", response.status),
            ),
            Assertion::StatusLt(n) => (
                response.status < *n,
                format!("status was {}", response.status),
            ),
            Assertion::StatusLe(n) => (
                response.status <= *n,
                format!("status was {}", response.status),
            ),
            Assertion::StatusGt(n) => (
                response.status > *n,
                format!("status was {}", response.status),
            ),
            Assertion::StatusGe(n) => (
                response.status >= *n,
                format!("status was {}", response.status),
            ),
            Assertion::HeaderExists(name) => match response.header(name) {
                Some(value) => (true, format!("{name}: {value}")),
                None => (false, format!("no {name} header")),
            },
            Assertion::HeaderContains { name, needle } => match response.header(name) {
                Some(value) => (
                    value
                        .to_ascii_lowercase()
                        .contains(&needle.to_ascii_lowercase()),
                    format!("{name}: {value}"),
                ),
                None => (false, format!("no {name} header")),
            },
            Assertion::HeaderEq { name, value } => match response.header(name) {
                Some(actual) => (actual == value.as_str(), format!("{name}: {actual}")),
                None => (false, format!("no {name} header")),
            },
            Assertion::JsonExists { path } => match json_value_at(&response.body, path) {
                Some(value) => (true, format!("{path} = {}", compact_json(&value))),
                None => (false, format!("{path} not found (or body is not JSON)")),
            },
            Assertion::JsonEq { path, expected } => match json_value_at(&response.body, path) {
                Some(value) => (
                    json_equals_literal(&value, expected),
                    format!("{path} = {}", compact_json(&value)),
                ),
                None => (false, format!("{path} not found (or body is not JSON)")),
            },
            Assertion::JsonContains { path, needle } => match json_value_at(&response.body, path) {
                Some(value) => {
                    let haystack = match &value {
                        serde_json::Value::String(s) => s.clone(),
                        other => compact_json(other),
                    };
                    (
                        haystack.contains(needle.as_str()),
                        format!("{path} = {}", compact_json(&value)),
                    )
                }
                None => (false, format!("{path} not found (or body is not JSON)")),
            },
            Assertion::BodyContains(needle) => (
                response.body.contains(needle.as_str()),
                format!("body is {} bytes", response.body.len()),
            ),
            Assertion::BodyNotContains(needle) => (
                !response.body.contains(needle.as_str()),
                format!("body is {} bytes", response.body.len()),
            ),
            Assertion::LatencyLt(ms) => (
                response.elapsed_ms < *ms,
                format!("latency was {} ms", response.elapsed_ms),
            ),
            Assertion::LatencyLe(ms) => (
                response.elapsed_ms <= *ms,
                format!("latency was {} ms", response.elapsed_ms),
            ),
        };
        AssertionResult {
            assertion: self.describe(),
            passed,
            detail,
        }
    }
}

fn compact_json(value: &serde_json::Value) -> String {
    let text = value.to_string();
    if text.chars().count() > 80 {
        let cut: String = text.chars().take(80).collect();
        format!("{cut}…")
    } else {
        text
    }
}

/// Compare a JSON value against a DSL literal: `"quoted"` and bare
/// words compare against string values; numbers/booleans/null parse
/// as JSON and compare structurally (so `42` matches `42.0` only if
/// serde_json considers them equal — it does not for int vs float
/// spellings with different representations in all cases; numeric
/// comparison falls back to f64 equality).
fn json_equals_literal(value: &serde_json::Value, literal: &str) -> bool {
    let literal = literal.trim();
    if let Some(unquoted) = strip_quotes(literal) {
        return value.as_str() == Some(unquoted);
    }
    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(literal) {
        if value == &parsed {
            return true;
        }
        if let (Some(a), Some(b)) = (value.as_f64(), parsed.as_f64()) {
            return a == b;
        }
        return false;
    }
    // Bare word: string comparison.
    value.as_str() == Some(literal)
}

fn strip_quotes(text: &str) -> Option<&str> {
    let text = text.trim();
    if text.len() >= 2
        && ((text.starts_with('"') && text.ends_with('"'))
            || (text.starts_with('\'') && text.ends_with('\'')))
    {
        Some(&text[1..text.len() - 1])
    } else {
        None
    }
}

/// Look up a JSON path in a response body. Path syntax: `$` (root),
/// `$.field`, `$.a.b`, `$.items[0]`, `$.items[0].id`, `$[0]`.
/// Returns `None` when the body is not JSON, the path is malformed,
/// or any step is absent.
pub fn json_value_at(body: &str, path: &str) -> Option<serde_json::Value> {
    let root: serde_json::Value = serde_json::from_str(body.trim()).ok()?;
    let mut current = &root;
    let mut rest = path.trim().strip_prefix('$')?;
    while !rest.is_empty() {
        if let Some(after_dot) = rest.strip_prefix('.') {
            let end = after_dot
                .find(|c| c == '.' || c == '[')
                .unwrap_or(after_dot.len());
            let field = &after_dot[..end];
            if field.is_empty() {
                return None;
            }
            current = current.get(field)?;
            rest = &after_dot[end..];
        } else if let Some(after_bracket) = rest.strip_prefix('[') {
            let close = after_bracket.find(']')?;
            let index: usize = after_bracket[..close].trim().parse().ok()?;
            current = current.get(index)?;
            rest = &after_bracket[close + 1..];
        } else {
            return None;
        }
    }
    Some(current.clone())
}

/// Parse one assertion line. See [`parse_assertions`] for the grammar.
pub fn parse_assertion(line: &str) -> Result<Assertion, String> {
    let line = line.trim();
    let mut words = line.splitn(2, char::is_whitespace);
    let head = words.next().unwrap_or("").to_ascii_lowercase();
    let rest = words.next().unwrap_or("").trim();
    match head.as_str() {
        "status" => {
            let (op, value) = split_operator(rest);
            let n: u16 = value
                .trim()
                .parse()
                .map_err(|_| format!("status assertion needs a number: {line:?}"))?;
            Ok(match op {
                "==" | "=" | "" => Assertion::StatusEq(n),
                "!=" => Assertion::StatusNe(n),
                "<" => Assertion::StatusLt(n),
                "<=" => Assertion::StatusLe(n),
                ">" => Assertion::StatusGt(n),
                ">=" => Assertion::StatusGe(n),
                other => return Err(format!("unknown status operator {other:?}")),
            })
        }
        "latency" => {
            let (op, value) = split_operator(rest);
            let digits: String = value.trim().trim_end_matches("ms").trim().to_string();
            let ms: u64 = digits
                .parse()
                .map_err(|_| format!("latency assertion needs milliseconds: {line:?}"))?;
            Ok(match op {
                "<" | "" => Assertion::LatencyLt(ms),
                "<=" => Assertion::LatencyLe(ms),
                other => return Err(format!("latency supports < and <=, not {other:?}")),
            })
        }
        "header" => {
            // header <name> (exists | contains <rest> | == <rest>)
            let mut parts = rest.splitn(2, char::is_whitespace);
            let name = parts.next().unwrap_or("");
            let tail = parts.next().unwrap_or("").trim();
            if name.is_empty() || tail.is_empty() {
                return Err(format!(
                    "header assertion needs a name and a check: {line:?}"
                ));
            }
            if tail.eq_ignore_ascii_case("exists") {
                return Ok(Assertion::HeaderExists(name.to_string()));
            }
            if let Some(needle) = strip_keyword(tail, "contains") {
                return Ok(Assertion::HeaderContains {
                    name: name.to_string(),
                    needle: unquote(needle),
                });
            }
            let (op, value) = split_operator(tail);
            if op == "==" || op == "=" {
                return Ok(Assertion::HeaderEq {
                    name: name.to_string(),
                    value: unquote(value.trim()),
                });
            }
            Err(format!("unknown header check in {line:?}"))
        }
        "json" => {
            // json <path> (exists | contains <rest> | == <rest>)
            let mut parts = rest.splitn(2, char::is_whitespace);
            let path = parts.next().unwrap_or("");
            let tail = parts.next().unwrap_or("").trim();
            if !path.starts_with('$') || tail.is_empty() {
                return Err(format!(
                    "json assertion needs a $-path and a check: {line:?}"
                ));
            }
            if tail.eq_ignore_ascii_case("exists") {
                return Ok(Assertion::JsonExists {
                    path: path.to_string(),
                });
            }
            if let Some(needle) = strip_keyword(tail, "contains") {
                return Ok(Assertion::JsonContains {
                    path: path.to_string(),
                    needle: unquote(needle),
                });
            }
            let (op, value) = split_operator(tail);
            if op == "==" || op == "=" {
                return Ok(Assertion::JsonEq {
                    path: path.to_string(),
                    expected: value.trim().to_string(),
                });
            }
            Err(format!("unknown json check in {line:?}"))
        }
        "body" => {
            if let Some(needle) =
                strip_keyword(rest, "not contains").or_else(|| strip_keyword(rest, "!contains"))
            {
                return Ok(Assertion::BodyNotContains(unquote(needle)));
            }
            if let Some(needle) = strip_keyword(rest, "contains") {
                return Ok(Assertion::BodyContains(unquote(needle)));
            }
            Err(format!("body assertion needs 'contains': {line:?}"))
        }
        _ => Err(format!(
            "unknown assertion {line:?} (expected status, header, json, body, or latency)"
        )),
    }
}

/// Split a leading comparison operator off `text`, returning
/// `(operator, remainder)`. No operator yields `("", text)`.
fn split_operator(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    for op in ["==", "!=", "<=", ">=", "<", ">", "="] {
        if let Some(rest) = text.strip_prefix(op) {
            return (op, rest.trim_start());
        }
    }
    ("", text)
}

/// If `text` starts with `keyword` (case-insensitive) followed by
/// whitespace, return the remainder.
fn strip_keyword<'a>(text: &'a str, keyword: &str) -> Option<&'a str> {
    let head = text.get(..keyword.len())?;
    if !head.eq_ignore_ascii_case(keyword) {
        return None;
    }
    let rest = &text[keyword.len()..];
    if rest.is_empty() || !rest.starts_with(char::is_whitespace) {
        return None;
    }
    Some(rest.trim())
}

fn unquote(text: &str) -> String {
    match strip_quotes(text.trim()) {
        Some(inner) => inner.to_string(),
        None => text.trim().to_string(),
    }
}

/// Parse an assertion block: one assertion per line, blank lines and
/// `#` comments ignored. Grammar:
///
/// ```text
/// status == 200            (also !=, <, <=, >, >=; bare number = ==)
/// header Content-Type contains json
/// header X-Request-Id exists
/// header Cache-Control == no-store
/// json $.data.id == 42     (also "quoted", true, null, bare words)
/// json $.user.name contains Ali
/// json $.items[0] exists
/// body contains "ok"       (quotes optional)
/// body not contains error
/// latency < 500ms          (also <=; ms suffix optional)
/// ```
///
/// The first malformed line errors with its line number.
pub fn parse_assertions(text: &str) -> Result<Vec<Assertion>, String> {
    let mut out = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        out.push(parse_assertion(line).map_err(|e| format!("line {}: {e}", index + 1))?);
    }
    Ok(out)
}

/// Evaluate every assertion; results in input order.
pub fn evaluate_all(assertions: &[Assertion], response: &Response) -> Vec<AssertionResult> {
    assertions.iter().map(|a| a.evaluate(response)).collect()
}

/// `(passed, total)` for a result set.
pub fn assertion_score(results: &[AssertionResult]) -> (usize, usize) {
    (results.iter().filter(|r| r.passed).count(), results.len())
}

// ---------------------------------------------------------------------------
// Response diff
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Same,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub text: String,
}

/// The difference between two responses (`a` → `b`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResponseDiff {
    /// `Some((a_status, b_status))` when the status changed.
    pub status: Option<(u16, u16)>,
    /// `(a_ms, b_ms)` always, for the latency line.
    pub latency_ms: (u64, u64),
    /// Headers present in `b` but not `a` (name, value), b's order.
    pub headers_added: Vec<(String, String)>,
    /// Headers present in `a` but not `b`, a's order.
    pub headers_removed: Vec<(String, String)>,
    /// Headers in both with different values: (name, a_value, b_value).
    pub headers_changed: Vec<(String, String, String)>,
    /// LCS line diff of the bodies.
    pub body: Vec<DiffLine>,
}

impl ResponseDiff {
    pub fn is_identical(&self) -> bool {
        self.status.is_none()
            && self.headers_added.is_empty()
            && self.headers_removed.is_empty()
            && self.headers_changed.is_empty()
            && self.body.iter().all(|l| l.kind == DiffLineKind::Same)
    }

    pub fn body_added(&self) -> usize {
        self.body
            .iter()
            .filter(|l| l.kind == DiffLineKind::Added)
            .count()
    }

    pub fn body_removed(&self) -> usize {
        self.body
            .iter()
            .filter(|l| l.kind == DiffLineKind::Removed)
            .count()
    }

    /// Unified-style text rendering for either surface.
    pub fn render(&self) -> String {
        let mut out = String::new();
        match self.status {
            Some((a, b)) => out.push_str(&format!("status: {a} → {b}\n")),
            None => out.push_str("status: unchanged\n"),
        }
        out.push_str(&format!(
            "latency: {} ms → {} ms\n",
            self.latency_ms.0, self.latency_ms.1
        ));
        for (name, value) in &self.headers_removed {
            out.push_str(&format!("- {name}: {value}\n"));
        }
        for (name, value) in &self.headers_added {
            out.push_str(&format!("+ {name}: {value}\n"));
        }
        for (name, a, b) in &self.headers_changed {
            out.push_str(&format!("~ {name}: {a} → {b}\n"));
        }
        if self.body_added() + self.body_removed() > 0 {
            out.push_str(&format!(
                "body: +{} -{} lines\n",
                self.body_added(),
                self.body_removed()
            ));
            for line in &self.body {
                let sign = match line.kind {
                    DiffLineKind::Same => ' ',
                    DiffLineKind::Added => '+',
                    DiffLineKind::Removed => '-',
                };
                out.push_str(&format!("{sign} {}\n", line.text));
            }
        } else {
            out.push_str("body: unchanged\n");
        }
        out
    }
}

/// Compare two responses. Header comparison is by case-insensitive
/// name using each side's first value for that name.
pub fn diff_responses(a: &Response, b: &Response) -> ResponseDiff {
    let mut diff = ResponseDiff {
        status: (a.status != b.status).then_some((a.status, b.status)),
        latency_ms: (a.elapsed_ms, b.elapsed_ms),
        ..ResponseDiff::default()
    };
    let mut seen_in_a: Vec<String> = Vec::new();
    for (name, value) in &a.headers {
        let key = name.to_ascii_lowercase();
        if seen_in_a.contains(&key) {
            continue;
        }
        seen_in_a.push(key);
        match b.header(name) {
            None => diff.headers_removed.push((name.clone(), value.clone())),
            Some(b_value) if b_value != value.as_str() => {
                diff.headers_changed
                    .push((name.clone(), value.clone(), b_value.to_string()));
            }
            Some(_) => {}
        }
    }
    let mut seen_in_b: Vec<String> = Vec::new();
    for (name, value) in &b.headers {
        let key = name.to_ascii_lowercase();
        if seen_in_b.contains(&key) {
            continue;
        }
        seen_in_b.push(key);
        if a.header(name).is_none() {
            diff.headers_added.push((name.clone(), value.clone()));
        }
    }
    diff.body = diff_lines(&a.body, &b.body);
    diff
}

/// `"200 OK"`, or just `"200"` when no reason phrase is known.
fn status_label(response: &Response) -> String {
    if response.status_text.is_empty() {
        format!("{}", response.status)
    } else {
        format!("{} {}", response.status, response.status_text)
    }
}

/// Flatten [`diff_responses`] into display-ready surface data
/// (`super::http_client::ResponseDiff` — the flat line-oriented
/// counterpart of this module's structured [`ResponseDiff`]):
///
/// - `status_line`: `"200 OK → 500 Internal Server Error"`, both
///   sides always shown.
/// - `header_changes`: `- Name: value` (removed), `+ Name: value`
///   (added), `~ Name: old → new` (changed), in that order; empty
///   when headers match.
/// - `body_diff_lines`: `- `/`+ `/`  `-prefixed LCS lines; empty
///   when the bodies are identical.
/// - `latency_delta_ms`: `b` minus `a`, signed and saturated.
///
/// Executed responses (`super::http_client::HttpResponse`) go
/// through `super::http_client::diff_summary`, which delegates here.
pub fn diff_summary(a: &Response, b: &Response) -> super::http_client::ResponseDiff {
    let diff = diff_responses(a, b);
    let mut header_changes: Vec<String> = Vec::new();
    for (name, value) in &diff.headers_removed {
        header_changes.push(format!("- {name}: {value}"));
    }
    for (name, value) in &diff.headers_added {
        header_changes.push(format!("+ {name}: {value}"));
    }
    for (name, a_value, b_value) in &diff.headers_changed {
        header_changes.push(format!("~ {name}: {a_value} → {b_value}"));
    }
    let body_diff_lines = if diff.body_added() + diff.body_removed() == 0 {
        Vec::new()
    } else {
        diff.body
            .iter()
            .map(|line| {
                let sign = match line.kind {
                    DiffLineKind::Same => ' ',
                    DiffLineKind::Added => '+',
                    DiffLineKind::Removed => '-',
                };
                format!("{sign} {}", line.text)
            })
            .collect()
    };
    super::http_client::ResponseDiff {
        status_line: format!("{} → {}", status_label(a), status_label(b)),
        header_changes,
        body_diff_lines,
        latency_delta_ms: (i128::from(b.elapsed_ms) - i128::from(a.elapsed_ms))
            .clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64,
    }
}

/// LCS line diff. Common prefix/suffix are trimmed first; if the
/// remaining middle is huge (product of line counts over the cap),
/// it degrades to remove-all/add-all for the middle rather than
/// allocating an unbounded DP table on a multi-megabyte body.
fn diff_lines(a_body: &str, b_body: &str) -> Vec<DiffLine> {
    let a: Vec<&str> = a_body.lines().collect();
    let b: Vec<&str> = b_body.lines().collect();
    let mut prefix = 0;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < a.len() - prefix
        && suffix < b.len() - prefix
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let a_mid = &a[prefix..a.len() - suffix];
    let b_mid = &b[prefix..b.len() - suffix];

    let mut out: Vec<DiffLine> = Vec::new();
    for line in &a[..prefix] {
        out.push(DiffLine {
            kind: DiffLineKind::Same,
            text: line.to_string(),
        });
    }
    const LCS_CELL_CAP: usize = 1_000_000;
    if a_mid.len().saturating_mul(b_mid.len()) > LCS_CELL_CAP {
        for line in a_mid {
            out.push(DiffLine {
                kind: DiffLineKind::Removed,
                text: line.to_string(),
            });
        }
        for line in b_mid {
            out.push(DiffLine {
                kind: DiffLineKind::Added,
                text: line.to_string(),
            });
        }
    } else {
        // DP over suffixes: dp[i][j] = LCS length of a_mid[i..], b_mid[j..].
        let (n, m) = (a_mid.len(), b_mid.len());
        let mut dp = vec![vec![0usize; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                dp[i][j] = if a_mid[i] == b_mid[j] {
                    dp[i + 1][j + 1] + 1
                } else {
                    dp[i + 1][j].max(dp[i][j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if a_mid[i] == b_mid[j] {
                out.push(DiffLine {
                    kind: DiffLineKind::Same,
                    text: a_mid[i].to_string(),
                });
                i += 1;
                j += 1;
            } else if dp[i + 1][j] >= dp[i][j + 1] {
                out.push(DiffLine {
                    kind: DiffLineKind::Removed,
                    text: a_mid[i].to_string(),
                });
                i += 1;
            } else {
                out.push(DiffLine {
                    kind: DiffLineKind::Added,
                    text: b_mid[j].to_string(),
                });
                j += 1;
            }
        }
        for line in &a_mid[i..] {
            out.push(DiffLine {
                kind: DiffLineKind::Removed,
                text: line.to_string(),
            });
        }
        for line in &b_mid[j..] {
            out.push(DiffLine {
                kind: DiffLineKind::Added,
                text: line.to_string(),
            });
        }
    }
    for line in &a[a.len() - suffix..] {
        out.push(DiffLine {
            kind: DiffLineKind::Same,
            text: line.to_string(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotenv_parsing() {
        let env = parse_dotenv(
            ".env",
            "# comment\nexport HOST=https://api.example.com\nPORT = 8080\n\
             QUOTED=\"line1\\nline2\"\nSINGLE='literal $x'\n\
             TRAILING=value # note\nEMPTY=\n",
        )
        .unwrap();
        assert_eq!(env.get("HOST"), Some("https://api.example.com"));
        assert_eq!(env.get("PORT"), Some("8080"));
        assert_eq!(env.get("QUOTED"), Some("line1\nline2"));
        assert_eq!(env.get("SINGLE"), Some("literal $x"));
        assert_eq!(env.get("TRAILING"), Some("value"));
        assert_eq!(env.get("EMPTY"), Some(""));
        assert!(parse_dotenv(".env", "NO_EQUALS_HERE\n").is_err());
        assert!(parse_dotenv(".env", "9BAD=x\n").is_err());
        assert!(parse_dotenv(".env", "A=\"unterminated\n").is_err());
    }

    #[test]
    fn json_envs_with_shared_defaults() {
        let envs = parse_json_envs(
            r#"{
              "$shared": {"version": "v1", "timeout": 30},
              "dev":  {"host": "http://localhost:3000"},
              "prod": {"host": "https://api.example.com", "version": "v2"}
            }"#,
        )
        .unwrap();
        assert_eq!(envs.len(), 2);
        let dev = envs.iter().find(|e| e.name == "dev").unwrap();
        let prod = envs.iter().find(|e| e.name == "prod").unwrap();
        assert_eq!(dev.get("version"), Some("v1")); // from $shared
        assert_eq!(dev.get("timeout"), Some("30")); // number stringified
        assert_eq!(prod.get("version"), Some("v2")); // env overrides shared
        // Flat shape becomes one "default" env.
        let flat = parse_json_envs(r#"{"host": "x", "debug": true}"#).unwrap();
        assert_eq!(flat.len(), 1);
        assert_eq!(flat[0].name, "default");
        assert_eq!(flat[0].get("debug"), Some("true"));
        assert!(parse_json_envs("[1,2]").is_err());
        assert!(parse_json_envs("not json").is_err());
    }

    #[test]
    fn resolver_precedence_nesting_and_cycles() {
        let mut base = Env::new("base");
        base.set("host", "base.example.com");
        base.set("url", "https://{{host}}/api");
        base.set("token", "base-token");
        let mut dev = Env::new("dev");
        dev.set("host", "localhost:3000");
        let mut resolver = EnvResolver::from_layers(vec![base, dev]);
        // Later layer wins; nested reference sees the winning value.
        assert_eq!(
            resolver.resolve_template("{{url}}/users").text,
            "https://localhost:3000/api/users"
        );
        // Overrides beat every layer.
        resolver.set_override("host", "override.example.com");
        assert_eq!(
            resolver.resolve_value("url").as_deref(),
            Some("https://override.example.com/api")
        );
        // Missing variables stay literal and are reported.
        let resolved = resolver.resolve_template("{{missing}}/x {{ token }}");
        assert_eq!(resolved.text, "{{missing}}/x base-token");
        assert_eq!(resolved.missing, vec!["missing".to_string()]);
        assert!(!resolved.is_complete());
        // Cycles are detected, not looped on.
        let mut cyclic = Env::new("c");
        cyclic.set("a", "{{b}}");
        cyclic.set("b", "{{a}}");
        let resolver = EnvResolver::from_layers(vec![cyclic]);
        let resolved = resolver.resolve_template("{{a}}");
        assert_eq!(resolved.text, "{{a}}");
        assert!(!resolved.cycles.is_empty());
        assert_eq!(
            template_variables("{{a}}/{{ b }}/{{a}}"),
            vec!["a".to_string(), "b".to_string()]
        );
    }

    fn sample_response() -> Response {
        let mut r = Response::new("GET", "https://api.example.com/users/42", 200);
        r.status_text = "OK".to_string();
        r.headers = vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("X-Request-Id".to_string(), "abc-123".to_string()),
        ];
        r.body = r#"{"data": {"id": 42, "name": "Alice"}, "ok": true}"#.to_string();
        r.elapsed_ms = 123;
        r.timestamp_ms = 1_000;
        r
    }

    #[test]
    fn history_bound_search_and_round_trip() {
        let mut store = HistoryStore::with_capacity(3);
        for i in 0..5u16 {
            let mut r = Response::new("GET", format!("https://x/{i}"), 200 + i);
            r.body = format!("body {i}\twith\ttabs\nand lines");
            r.timestamp_ms = u64::from(i);
            store.push(r);
        }
        assert_eq!(store.len(), 3); // bounded, oldest evicted
        assert_eq!(store.latest().unwrap().url, "https://x/4");
        assert_eq!(store.get_from_newest(2).unwrap().url, "https://x/2");
        assert_eq!(store.search("BODY 3").len(), 1);
        assert_eq!(store.search("").len(), 3);
        assert_eq!(store.filter_by_status_class(2).len(), 3);
        let stats = store.stats();
        assert_eq!((stats.total, stats.success), (3, 3));
        // Persistence round-trips exactly, escapes and all.
        let text = store.to_lines();
        let loaded = HistoryStore::from_lines(&text, 3).unwrap();
        assert_eq!(loaded, store);
        // Loading into a smaller capacity keeps the newest.
        let small = HistoryStore::from_lines(&text, 2).unwrap();
        assert_eq!(small.len(), 2);
        assert_eq!(small.latest().unwrap().url, "https://x/4");
        assert!(HistoryStore::from_lines("entry\t1\t2\t200\tGET\tu\t\t\n", 3).is_err());
        assert!(HistoryStore::from_lines("bogus\n", 3).is_err());
    }

    #[test]
    fn assertions_parse_and_evaluate() {
        let assertions = parse_assertions(
            "# checks\n\
             status == 200\n\
             status < 300\n\
             header Content-Type contains json\n\
             header X-Request-Id exists\n\
             json $.data.id == 42\n\
             json $.data.name == Alice\n\
             json $.data.name contains Ali\n\
             json $.ok == true\n\
             body contains \"Alice\"\n\
             body not contains error\n\
             latency < 500ms\n",
        )
        .unwrap();
        assert_eq!(assertions.len(), 11);
        let results = evaluate_all(&assertions, &sample_response());
        assert_eq!(assertion_score(&results), (11, 11), "{results:?}");
        // Failures report what was observed.
        let failing =
            parse_assertions("status == 201\njson $.data.id == 7\nlatency < 100\n").unwrap();
        let results = evaluate_all(&failing, &sample_response());
        assert_eq!(assertion_score(&results), (0, 3));
        assert!(results[0].detail.contains("200"));
        assert!(results[1].detail.contains("42"));
        // describe() round-trips through the parser.
        for assertion in &assertions {
            assert_eq!(parse_assertion(&assertion.describe()).unwrap(), *assertion);
        }
        assert!(parse_assertions("status == soon\n").is_err());
        assert!(parse_assertions("frobnicate the thing\n").is_err());
        assert!(parse_assertions("json data.id == 42\n").is_err());
    }

    #[test]
    fn json_path_lookup() {
        let body = r#"{"items": [{"id": 1}, {"id": 2}], "total": 2}"#;
        assert_eq!(json_value_at(body, "$.total"), Some(serde_json::json!(2)));
        assert_eq!(
            json_value_at(body, "$.items[1].id"),
            Some(serde_json::json!(2))
        );
        assert_eq!(json_value_at(body, "$.missing"), None);
        assert_eq!(json_value_at(body, "$.items[9]"), None);
        assert_eq!(json_value_at("not json", "$.total"), None);
        assert_eq!(json_value_at(body, "total"), None);
        assert!(json_value_at(body, "$").is_some());
    }

    #[test]
    fn diff_reports_status_headers_and_body() {
        let a = sample_response();
        let mut b = sample_response();
        b.status = 500;
        b.elapsed_ms = 900;
        b.headers = vec![
            ("Content-Type".to_string(), "text/html".to_string()),
            ("Retry-After".to_string(), "30".to_string()),
        ];
        b.body = "line1\nchanged\nline3".to_string();
        let mut a2 = a.clone();
        a2.body = "line1\noriginal\nline3".to_string();
        let diff = diff_responses(&a2, &b);
        assert_eq!(diff.status, Some((200, 500)));
        assert_eq!(diff.headers_added.len(), 1);
        assert_eq!(diff.headers_added[0].0, "Retry-After");
        assert_eq!(diff.headers_removed.len(), 1);
        assert_eq!(diff.headers_removed[0].0, "X-Request-Id");
        assert_eq!(diff.headers_changed.len(), 1);
        assert_eq!(diff.body_added(), 1);
        assert_eq!(diff.body_removed(), 1);
        assert!(!diff.is_identical());
        let rendered = diff.render();
        assert!(rendered.contains("status: 200 → 500"), "{rendered}");
        assert!(rendered.contains("+ changed"), "{rendered}");
        // Identical responses diff to nothing.
        let same = diff_responses(&a, &a.clone());
        assert!(same.is_identical());
        assert!(same.render().contains("body: unchanged"));
    }

    #[test]
    fn diff_summary_flattens_for_surfaces() {
        let mut a = sample_response();
        a.body = "line1\noriginal\nline3".to_string();
        let mut b = sample_response();
        b.status = 500;
        b.status_text = "Internal Server Error".to_string();
        b.elapsed_ms = 900;
        b.headers = vec![
            ("Content-Type".to_string(), "text/html".to_string()),
            ("Retry-After".to_string(), "30".to_string()),
        ];
        b.body = "line1\nchanged\nline3".to_string();
        let summary = diff_summary(&a, &b);
        assert_eq!(summary.status_line, "200 OK → 500 Internal Server Error");
        assert_eq!(
            summary.header_changes,
            vec![
                "- X-Request-Id: abc-123".to_string(),
                "+ Retry-After: 30".to_string(),
                "~ Content-Type: application/json → text/html".to_string(),
            ]
        );
        assert_eq!(
            summary.body_diff_lines,
            vec![
                "  line1".to_string(),
                "- original".to_string(),
                "+ changed".to_string(),
                "  line3".to_string(),
            ]
        );
        assert_eq!(summary.latency_delta_ms, 777); // 900 - 123
        // Identical: empty change lists, zero delta, both sides shown.
        let same = diff_summary(&a, &a.clone());
        assert_eq!(same.status_line, "200 OK → 200 OK");
        assert!(same.header_changes.is_empty());
        assert!(same.body_diff_lines.is_empty());
        assert_eq!(same.latency_delta_ms, 0);
        // Missing reason phrase degrades to the bare code.
        let mut bare = sample_response();
        bare.status_text = String::new();
        assert_eq!(diff_summary(&bare, &bare.clone()).status_line, "200 → 200");
    }

    #[test]
    fn env_set_selection_drives_substitution() {
        let envs = parse_json_envs(
            r#"{"$shared": {"version": "v1"},
                "dev": {"host": "dev.example.com"},
                "prod": {"host": "api.example.com"}}"#,
        )
        .unwrap();
        let mut set = EnvSet::new(envs);
        // Nothing selected: placeholder stays literal and is reported.
        let unresolved = set.resolve_template("https://{{host}}/{{version}}");
        assert!(!unresolved.is_complete());
        assert!(set.select(Some("prod")));
        assert_eq!(set.selected_name(), Some("prod"));
        let resolved = set.resolve_template("https://{{host}}/{{version}}");
        assert_eq!(resolved.text, "https://api.example.com/v1");
        assert!(resolved.is_complete());
        // Unknown name: selection unchanged, not silently cleared.
        assert!(!set.select(Some("staging")));
        assert_eq!(set.selected_name(), Some("prod"));
        // Switching selection changes substitution.
        assert!(set.select(Some("dev")));
        assert_eq!(set.resolve_template("{{host}}").text, "dev.example.com");
        assert!(set.select(None));
        assert_eq!(set.selected_name(), None);
    }
}
