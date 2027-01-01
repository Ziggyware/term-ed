//! Shared-core model for the flagship MCP Utility page.
//!
//! Pure data and logic only: no UI, no threads, no network. The app bridge
//! fills [`UtilityState`] from the live MCP layer (servers, tools, resources,
//! prompts, call history) and the renderers (desktop + TUI) draw from it.
//! Everything here is deterministic and unit-tested in-file.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// Which pane of the utility page is showing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UtilityTab {
    Tools,
    Resources,
    Prompts,
    Log,
    Config,
}

impl UtilityTab {
    pub fn label(self) -> &'static str {
        match self {
            UtilityTab::Tools => "Tools",
            UtilityTab::Resources => "Resources",
            UtilityTab::Prompts => "Prompts",
            UtilityTab::Log => "Log",
            UtilityTab::Config => "Config",
        }
    }

    pub fn next(self) -> Self {
        match self {
            UtilityTab::Tools => UtilityTab::Resources,
            UtilityTab::Resources => UtilityTab::Prompts,
            UtilityTab::Prompts => UtilityTab::Log,
            UtilityTab::Log => UtilityTab::Config,
            UtilityTab::Config => UtilityTab::Tools,
        }
    }

    pub fn all() -> [Self; 5] {
        [
            UtilityTab::Tools,
            UtilityTab::Resources,
            UtilityTab::Prompts,
            UtilityTab::Log,
            UtilityTab::Config,
        ]
    }
}

/// Which column of the utility page currently owns the keyboard.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UtilityFocus {
    Servers,
    Items,
    Detail,
}

/// One configured MCP server as the bridge last observed it.
#[derive(Clone, Debug, Default)]
pub struct ServerInfo {
    pub name: String,
    pub transport: String,
    pub source: String,
    /// connected | connecting | failed | disabled | unknown
    pub status: String,
    pub enabled: bool,
    pub latency_ms: Option<u64>,
    pub error: Option<String>,
    pub tool_count: usize,
    pub resource_count: usize,
    pub prompt_count: usize,
    /// Names only — never secret values.
    pub env_keys: Vec<String>,
    pub config_preview: String,
}

#[derive(Clone, Debug)]
pub struct ToolInfo {
    pub server: String,
    pub name: String,
    pub description: String,
    pub schema: Value,
    pub authority: String,
}

#[derive(Clone, Debug)]
pub struct ResourceInfo {
    pub server: String,
    pub uri: String,
    pub name: String,
    pub mime: String,
    pub description: String,
}

#[derive(Clone, Debug)]
pub struct PromptInfo {
    pub server: String,
    pub name: String,
    pub description: String,
    pub args: Vec<PromptArg>,
}

#[derive(Clone, Debug)]
pub struct PromptArg {
    pub name: String,
    pub required: bool,
    pub description: String,
}

/// One editable argument field, derived from a tool's JSON Schema (or from
/// prompt arguments). `value` is the text the user typed / the schema default.
#[derive(Clone, Debug)]
pub struct FormField {
    pub name: String,
    pub ty: String,
    pub required: bool,
    pub description: String,
    pub enum_values: Vec<String>,
    pub value: String,
}

/// Resolve a JSON Schema `type` entry to a single type name. Handles type
/// arrays (`["string", "null"]` -> `"string"`, preferring the first
/// non-`"null"` entry) and falls back to `"string"` when absent/unknown.
fn schema_type(prop: &Value) -> String {
    match prop.get("type") {
        Some(Value::String(t)) if !t.is_empty() => t.clone(),
        Some(Value::Array(types)) => {
            let names: Vec<&str> = types.iter().filter_map(Value::as_str).collect();
            names
                .iter()
                .copied()
                .find(|t| *t != "null")
                .or_else(|| names.first().copied())
                .unwrap_or("string")
                .to_string()
        }
        _ => "string".to_string(),
    }
}

/// Render a schema `default` / enum entry as form text.
fn value_as_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Array(_) | Value::Object(_) => {
            serde_json::to_string(v).unwrap_or_default()
        }
    }
}

/// Build editable form fields from a tool input schema's `properties`.
///
/// Each field carries its type (type arrays resolved via [`schema_type`]),
/// whether it is listed in `required`, its `description`, its `enum` values
/// (stringified), and a `value` prefilled from `default`. Fields are sorted
/// required-first, then by name. A schema without object `properties`
/// yields no fields.
pub fn form_fields(schema: &Value) -> Vec<FormField> {
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut fields: Vec<FormField> = properties
        .iter()
        .map(|(name, prop)| FormField {
            name: name.clone(),
            ty: schema_type(prop),
            required: required.contains(&name.as_str()),
            description: prop
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            enum_values: prop
                .get("enum")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().map(value_as_text).collect())
                .unwrap_or_default(),
            value: prop.get("default").map(value_as_text).unwrap_or_default(),
        })
        .collect();
    fields.sort_by(|a, b| {
        b.required
            .cmp(&a.required)
            .then_with(|| a.name.cmp(&b.name))
    });
    fields
}

/// Parse one field's text into a JSON value according to its type.
/// `object` / `array` / `json` values are parsed as JSON text.
fn parse_field_value(field: &FormField) -> Result<Value, String> {
    let text = field.value.trim();
    match field.ty.as_str() {
        "integer" => text
            .parse::<i64>()
            .map(Value::from)
            .map_err(|_| format!("'{}' must be an integer, got '{}'", field.name, text)),
        "number" => {
            let n: f64 = text.parse().map_err(|_| {
                format!("'{}' must be a number, got '{}'", field.name, text)
            })?;
            serde_json::Number::from_f64(n)
                .map(Value::Number)
                .ok_or_else(|| format!("'{}' must be a finite number", field.name))
        }
        "boolean" => match text.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Ok(Value::Bool(true)),
            "false" | "0" | "no" => Ok(Value::Bool(false)),
            _ => Err(format!(
                "'{}' must be true or false, got '{}'",
                field.name, text
            )),
        },
        "object" | "array" | "json" => {
            let parsed: Value = serde_json::from_str(text).map_err(|e| {
                format!("'{}' must be valid JSON: {}", field.name, e)
            })?;
            let kind_ok = match field.ty.as_str() {
                "object" => parsed.is_object(),
                "array" => parsed.is_array(),
                _ => true,
            };
            if kind_ok {
                Ok(parsed)
            } else {
                Err(format!(
                    "'{}' must be a JSON {}, got '{}'",
                    field.name, field.ty, text
                ))
            }
        }
        // "string" and anything unrecognised is passed through verbatim.
        _ => Ok(Value::String(field.value.clone())),
    }
}

/// Assemble the arguments object from filled form fields.
///
/// Values are parsed per field type (integer / number / boolean /
/// object / array / json / string). An empty optional field is omitted; an
/// empty required field is an error naming the field. When a field has
/// `enum_values`, the entered text must be one of them.
pub fn build_args(fields: &[FormField]) -> Result<Value, String> {
    let mut args = serde_json::Map::new();
    for field in fields {
        if field.value.trim().is_empty() {
            if field.required {
                return Err(format!("'{}' is required", field.name));
            }
            continue;
        }
        if !field.enum_values.is_empty()
            && !field.enum_values.iter().any(|v| v == field.value.trim())
        {
            return Err(format!(
                "'{}' must be one of: {}",
                field.name,
                field.enum_values.join(", ")
            ));
        }
        args.insert(field.name.clone(), parse_field_value(field)?);
    }
    Ok(Value::Object(args))
}

/// Does `value` satisfy a schema `type` entry (string or array of strings)?
fn type_matches(type_entry: Option<&Value>, value: &Value) -> bool {
    let names: Vec<&str> = match type_entry {
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(types)) => types.iter().filter_map(Value::as_str).collect(),
        _ => return true, // no declared type: anything goes
    };
    if names.is_empty() {
        return true;
    }
    names.iter().any(|t| match *t {
        "string" => value.is_string(),
        "integer" => {
            value.is_i64()
                || value.is_u64()
                || value
                    .as_f64()
                    .is_some_and(|f| f.is_finite() && f.fract() == 0.0)
        }
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "object" => value.is_object(),
        "array" => value.is_array(),
        "null" => value.is_null(),
        _ => true, // unknown type names are not enforced
    })
}

/// Validate an arguments object against a tool input schema: every
/// `required` key must be present (and non-null unless the schema allows
/// null), declared primitive types must match, and `enum` membership is
/// enforced. Unknown keys are allowed — servers may accept more than the
/// schema advertises.
pub fn validate_args(schema: &Value, args: &Value) -> Result<(), String> {
    let Some(args_obj) = args.as_object() else {
        return Err("arguments must be a JSON object".to_string());
    };
    let properties = schema.get("properties").and_then(Value::as_object);
    if let Some(required) = schema.get("required").and_then(Value::as_array) {
        for name in required.iter().filter_map(Value::as_str) {
            match args_obj.get(name) {
                None => return Err(format!("'{}' is required", name)),
                Some(Value::Null) => {
                    let allows_null = properties
                        .and_then(|p| p.get(name))
                        .is_some_and(|prop| match prop.get("type") {
                            Some(Value::String(t)) => t == "null",
                            Some(Value::Array(types)) => {
                                types.iter().any(|t| t.as_str() == Some("null"))
                            }
                            _ => false,
                        });
                    if !allows_null {
                        return Err(format!("'{}' is required", name));
                    }
                }
                Some(_) => {}
            }
        }
    }
    if let Some(properties) = properties {
        for (name, prop) in properties {
            let Some(value) = args_obj.get(name) else {
                continue;
            };
            if !type_matches(prop.get("type"), value) {
                return Err(format!(
                    "'{}' must be of type {}",
                    name,
                    schema_type(prop)
                ));
            }
            if let Some(allowed) = prop.get("enum").and_then(Value::as_array) {
                if !allowed.iter().any(|candidate| candidate == value) {
                    let choices: Vec<String> =
                        allowed.iter().map(value_as_text).collect();
                    return Err(format!(
                        "'{}' must be one of: {}",
                        name,
                        choices.join(", ")
                    ));
                }
            }
        }
    }
    Ok(())
}

/// One completed (or attempted) tool call, for the Log tab.
#[derive(Clone, Debug)]
pub struct CallRecord {
    pub when: String,
    pub server: String,
    pub tool: String,
    pub args_json: String,
    pub ok: bool,
    pub duration_ms: u64,
    pub decision: String,
    pub result_preview: String,
}

impl CallRecord {
    /// One-line log rendering: `[when] server/tool OK 42ms (decision) preview`.
    pub fn line(&self) -> String {
        let mut out = format!(
            "[{}] {}/{} {} {}ms",
            self.when,
            self.server,
            self.tool,
            if self.ok { "OK" } else { "ERR" },
            self.duration_ms
        );
        if !self.decision.trim().is_empty() {
            out.push_str(&format!(" ({})", self.decision.trim()));
        }
        let preview: String = self
            .result_preview
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !preview.is_empty() {
            out.push(' ');
            out.push_str(&preview);
        }
        out
    }
}

/// A named, reusable set of tool arguments the user saved from the page.
#[derive(Clone, Debug)]
pub struct SavedTest {
    pub server: String,
    pub tool: String,
    pub name: String,
    pub args_json: String,
}

/// Where saved tests live for a workspace root: `<root>/.termed/mcp-tests.json`.
pub fn saved_tests_path(root: &Path) -> PathBuf {
    root.join(".termed").join("mcp-tests.json")
}

/// Load saved tests, tolerantly: any error (missing file, bad JSON, wrong
/// shape) yields an empty list rather than failing the page.
pub fn load_saved_tests(root: &Path) -> Vec<SavedTest> {
    let Ok(text) = std::fs::read_to_string(saved_tests_path(root)) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let Some(entries) = parsed.as_array() else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|entry| {
            let obj = entry.as_object()?;
            let get = |key: &str| {
                obj.get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            };
            Some(SavedTest {
                server: get("server"),
                tool: get("tool"),
                name: get("name"),
                args_json: get("args_json"),
            })
        })
        .collect()
}

/// Persist saved tests to [`saved_tests_path`], creating `.termed` if
/// needed. The write is atomic-ish: contents land in a sibling temp file
/// first, then rename over the target, so a crash mid-write cannot leave a
/// truncated tests file behind.
pub fn save_saved_tests(root: &Path, tests: &[SavedTest]) -> Result<(), String> {
    let path = saved_tests_path(root);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    }
    let entries: Vec<Value> = tests
        .iter()
        .map(|t| {
            serde_json::json!({
                "server": t.server,
                "tool": t.tool,
                "name": t.name,
                "args_json": t.args_json,
            })
        })
        .collect();
    let text = serde_json::to_string_pretty(&Value::Array(entries))
        .map_err(|e| format!("cannot serialise saved tests: {}", e))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)
        .map_err(|e| format!("cannot write {}: {}", tmp.display(), e))?;
    std::fs::rename(&tmp, &path)
        .map_err(|e| format!("cannot replace {}: {}", path.display(), e))?;
    Ok(())
}

/// The whole page state. The bridge owns data refresh and side effects
/// (connecting, calling tools); this struct owns selection, filtering,
/// form construction and derived display lines.
#[derive(Clone, Debug)]
pub struct UtilityState {
    pub servers: Vec<ServerInfo>,
    pub tools: Vec<ToolInfo>,
    pub resources: Vec<ResourceInfo>,
    pub prompts: Vec<PromptInfo>,
    pub tab: UtilityTab,
    pub focus: UtilityFocus,
    pub server_sel: usize,
    pub item_sel: usize,
    pub search: String,
    pub searching: bool,
    pub form: Vec<FormField>,
    pub form_sel: usize,
    pub editing: bool,
    pub raw_json: bool,
    pub raw_text: String,
    pub result_title: String,
    pub result_text: String,
    pub result_scroll: usize,
    pub history: Vec<CallRecord>,
    pub saved: Vec<SavedTest>,
    pub status_line: String,
    pub connecting: bool,
    pub busy: bool,
    pub checked_files: Vec<String>,
    pub decisions: Vec<String>,
    pub sampling_line: String,
    pub density: String,
}

impl Default for UtilityState {
    fn default() -> Self {
        UtilityState {
            servers: Vec::new(),
            tools: Vec::new(),
            resources: Vec::new(),
            prompts: Vec::new(),
            tab: UtilityTab::Tools,
            focus: UtilityFocus::Servers,
            server_sel: 0,
            item_sel: 0,
            search: String::new(),
            searching: false,
            form: Vec::new(),
            form_sel: 0,
            editing: false,
            raw_json: false,
            raw_text: String::new(),
            result_title: String::new(),
            result_text: String::new(),
            result_scroll: 0,
            history: Vec::new(),
            saved: Vec::new(),
            status_line: String::new(),
            connecting: false,
            busy: false,
            checked_files: Vec::new(),
            decisions: Vec::new(),
            sampling_line: String::new(),
            density: "comfortable".to_string(),
        }
    }
}

impl UtilityState {
    pub fn selected_server(&self) -> Option<&ServerInfo> {
        self.servers.get(self.server_sel)
    }

    /// Case-insensitive substring match of the search text against any of
    /// the given haystacks. An empty search matches everything.
    fn search_matches(&self, haystacks: &[&str]) -> bool {
        let needle = self.search.trim().to_ascii_lowercase();
        needle.is_empty()
            || haystacks
                .iter()
                .any(|h| h.to_ascii_lowercase().contains(&needle))
    }

    /// Tools belonging to the selected server, narrowed by the search text
    /// (matched against name and description).
    pub fn visible_tools(&self) -> Vec<&ToolInfo> {
        let Some(server) = self.selected_server() else {
            return Vec::new();
        };
        self.tools
            .iter()
            .filter(|t| t.server == server.name)
            .filter(|t| self.search_matches(&[&t.name, &t.description]))
            .collect()
    }

    /// Resources belonging to the selected server, narrowed by the search
    /// text (matched against name, URI and description).
    pub fn visible_resources(&self) -> Vec<&ResourceInfo> {
        let Some(server) = self.selected_server() else {
            return Vec::new();
        };
        self.resources
            .iter()
            .filter(|r| r.server == server.name)
            .filter(|r| self.search_matches(&[&r.name, &r.uri, &r.description]))
            .collect()
    }

    /// Prompts belonging to the selected server, narrowed by the search
    /// text (matched against name and description).
    pub fn visible_prompts(&self) -> Vec<&PromptInfo> {
        let Some(server) = self.selected_server() else {
            return Vec::new();
        };
        self.prompts
            .iter()
            .filter(|p| p.server == server.name)
            .filter(|p| self.search_matches(&[&p.name, &p.description]))
            .collect()
    }

    /// Number of selectable items on the current tab. Log counts history
    /// entries; Config counts servers.
    pub fn item_count(&self) -> usize {
        match self.tab {
            UtilityTab::Tools => self.visible_tools().len(),
            UtilityTab::Resources => self.visible_resources().len(),
            UtilityTab::Prompts => self.visible_prompts().len(),
            UtilityTab::Log => self.history.len(),
            UtilityTab::Config => self.servers.len(),
        }
    }

    pub fn selected_tool(&self) -> Option<&ToolInfo> {
        self.visible_tools().get(self.item_sel).copied()
    }

    pub fn selected_resource(&self) -> Option<&ResourceInfo> {
        self.visible_resources().get(self.item_sel).copied()
    }

    pub fn selected_prompt(&self) -> Option<&PromptInfo> {
        self.visible_prompts().get(self.item_sel).copied()
    }

    /// Header summary computed from the real data on hand: servers up out
    /// of total, tool count, call count and the error rate across history.
    pub fn header_line(&self) -> String {
        let up = self
            .servers
            .iter()
            .filter(|s| s.status == "connected")
            .count();
        let calls = self.history.len();
        let errors = self.history.iter().filter(|r| !r.ok).count();
        let error_rate = if calls == 0 {
            0.0
        } else {
            errors as f64 * 100.0 / calls as f64
        };
        format!(
            "MCP: {}/{} servers up · {} tools · {} calls · {:.1}% errors",
            up,
            self.servers.len(),
            self.tools.len(),
            calls,
            error_rate
        )
    }

    /// Pull every selection index back inside its list's bounds. Call after
    /// data refreshes, tab switches or search edits.
    pub fn clamp(&mut self) {
        self.server_sel = if self.servers.is_empty() {
            0
        } else {
            self.server_sel.min(self.servers.len() - 1)
        };
        let items = self.item_count();
        self.item_sel = if items == 0 {
            0
        } else {
            self.item_sel.min(items - 1)
        };
        self.form_sel = if self.form.is_empty() {
            0
        } else {
            self.form_sel.min(self.form.len() - 1)
        };
        let result_lines = self.result_text.lines().count();
        self.result_scroll = if result_lines == 0 {
            0
        } else {
            self.result_scroll.min(result_lines - 1)
        };
    }

    /// (Re)build the argument form for the current selection: from the
    /// selected tool's schema, or — on the Prompts tab — from the selected
    /// prompt's arguments as plain string fields. Resets the field cursor
    /// and seeds `raw_text` with the prefilled defaults so toggling raw
    /// JSON starts from the same arguments.
    pub fn rebuild_form(&mut self) {
        self.form = if self.tab == UtilityTab::Prompts {
            match self.selected_prompt() {
                Some(prompt) => prompt
                    .args
                    .iter()
                    .map(|arg| FormField {
                        name: arg.name.clone(),
                        ty: "string".to_string(),
                        required: arg.required,
                        description: arg.description.clone(),
                        enum_values: Vec::new(),
                        value: String::new(),
                    })
                    .collect(),
                None => Vec::new(),
            }
        } else {
            match self.selected_tool() {
                Some(tool) => form_fields(&tool.schema),
                None => Vec::new(),
            }
        };
        self.form_sel = 0;
        self.editing = false;
        // Seed raw JSON from whatever defaults the form carries, ignoring
        // still-empty required fields so partial defaults survive.
        let optional: Vec<FormField> = self
            .form
            .iter()
            .cloned()
            .map(|mut f| {
                f.required = false;
                f
            })
            .collect();
        self.raw_text = match build_args(&optional) {
            Ok(args) => serde_json::to_string_pretty(&args).unwrap_or_else(|_| "{}".to_string()),
            Err(_) => "{}".to_string(),
        };
    }

    /// The schema `current_args` validates against: the selected prompt's
    /// arguments as a string-typed schema on the Prompts tab, otherwise
    /// the selected tool's input schema.
    fn active_schema(&self) -> Option<Value> {
        if self.tab == UtilityTab::Prompts {
            let prompt = self.selected_prompt()?;
            let mut properties = serde_json::Map::new();
            let mut required = Vec::new();
            for arg in &prompt.args {
                properties.insert(
                    arg.name.clone(),
                    serde_json::json!({ "type": "string" }),
                );
                if arg.required {
                    required.push(Value::String(arg.name.clone()));
                }
            }
            Some(serde_json::json!({
                "type": "object",
                "properties": Value::Object(properties),
                "required": Value::Array(required),
            }))
        } else {
            self.selected_tool().map(|tool| tool.schema.clone())
        }
    }

    /// The arguments the user has currently entered, validated. In raw
    /// mode `raw_text` is parsed as JSON (empty text means `{}`); in form
    /// mode the fields are assembled with [`build_args`]. Either way the
    /// result is checked with [`validate_args`] when a schema is active.
    pub fn current_args(&self) -> Result<Value, String> {
        let args = if self.raw_json {
            let text = self.raw_text.trim();
            if text.is_empty() {
                Value::Object(serde_json::Map::new())
            } else {
                let parsed: Value = serde_json::from_str(text)
                    .map_err(|e| format!("invalid JSON: {}", e))?;
                if !parsed.is_object() {
                    return Err("arguments must be a JSON object".to_string());
                }
                parsed
            }
        } else {
            build_args(&self.form)?
        };
        if let Some(schema) = self.active_schema() {
            validate_args(&schema, &args)?;
        }
        Ok(args)
    }

    /// Append a call to the history, dropping the oldest entries so at
    /// most `cap` records are kept (`cap == 0` keeps none).
    pub fn push_history(&mut self, rec: CallRecord, cap: usize) {
        self.history.push(rec);
        if self.history.len() > cap {
            let excess = self.history.len() - cap;
            self.history.drain(..excess);
        }
    }
}

/// Pretty-print JSON text; text that does not parse is returned unchanged.
pub fn pretty_json(text: &str) -> String {
    match serde_json::from_str::<Value>(text) {
        Ok(value) => serde_json::to_string_pretty(&value).unwrap_or_else(|_| text.to_string()),
        Err(_) => text.to_string(),
    }
}

/// An example `.mcp.json` the Config tab can offer as a starting point.
/// The `_note` key carries the secrets guidance (JSON has no comments):
/// reference environment variables instead of committing literal secrets.
pub fn template_config() -> &'static str {
    r#"{
  "_note": "Example MCP configuration. Never commit literal secrets: reference environment variables (for example ${MY_API_KEY}) and keep real values in your shell or a secret manager.",
  "mcpServers": {
    "example-stdio": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-filesystem", "."],
      "env": {
        "MY_API_KEY": "${MY_API_KEY}"
      }
    },
    "example-http": {
      "url": "https://example.com/mcp",
      "headers": {
        "Authorization": "Bearer ${MY_API_TOKEN}"
      }
    }
  }
}
"#
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Search text" },
                "limit": { "type": "integer", "default": 10 },
                "ratio": { "type": ["number", "null"] },
                "verbose": { "type": "boolean", "default": true },
                "mode": { "type": "string", "enum": ["fast", "deep"], "default": "fast" },
                "filter": { "type": "object" },
                "tags": { "type": "array" }
            },
            "required": ["query"]
        })
    }

    fn field(fields: &[FormField], name: &str) -> FormField {
        fields.iter().find(|f| f.name == name).unwrap().clone()
    }

    fn set(fields: &mut [FormField], name: &str, value: &str) {
        fields.iter_mut().find(|f| f.name == name).unwrap().value = value.to_string();
    }

    #[test]
    fn tab_labels_next_and_all() {
        let labels: Vec<&str> = UtilityTab::all().iter().map(|t| t.label()).collect();
        assert_eq!(labels, ["Tools", "Resources", "Prompts", "Log", "Config"]);
        let mut tab = UtilityTab::Tools;
        for _ in 0..5 {
            tab = tab.next();
        }
        assert_eq!(tab, UtilityTab::Tools);
        assert_eq!(UtilityTab::Config.next(), UtilityTab::Tools);
    }

    #[test]
    fn form_fields_sorted_required_first_with_defaults() {
        let fields = form_fields(&sample_schema());
        assert_eq!(fields.len(), 7);
        assert_eq!(fields[0].name, "query");
        assert!(fields[0].required);
        let rest: Vec<&str> = fields[1..].iter().map(|f| f.name.as_str()).collect();
        assert_eq!(rest, ["filter", "limit", "mode", "ratio", "tags", "verbose"]);
        assert_eq!(field(&fields, "limit").value, "10");
        assert_eq!(field(&fields, "verbose").value, "true");
        assert_eq!(field(&fields, "mode").value, "fast");
        assert_eq!(field(&fields, "mode").enum_values, ["fast", "deep"]);
        assert_eq!(field(&fields, "query").description, "Search text");
        // Type arrays resolve to the first non-null entry.
        assert_eq!(field(&fields, "ratio").ty, "number");
    }

    #[test]
    fn form_fields_tolerates_missing_properties() {
        assert!(form_fields(&json!({ "type": "object" })).is_empty());
        assert!(form_fields(&Value::Null).is_empty());
        assert!(form_fields(&json!("nope")).is_empty());
    }

    #[test]
    fn build_args_parses_types_and_omits_empty_optional() {
        let mut fields = form_fields(&sample_schema());
        set(&mut fields, "query", "hello");
        set(&mut fields, "ratio", "1.5");
        set(&mut fields, "filter", "{\"a\": 1}");
        set(&mut fields, "tags", "[\"x\"]");
        let args = build_args(&fields).unwrap();
        assert_eq!(args["query"], json!("hello"));
        assert_eq!(args["limit"], json!(10));
        assert_eq!(args["ratio"], json!(1.5));
        assert_eq!(args["verbose"], json!(true));
        assert_eq!(args["mode"], json!("fast"));
        assert_eq!(args["filter"], json!({ "a": 1 }));
        assert_eq!(args["tags"], json!(["x"]));
    }

    #[test]
    fn build_args_empty_required_errors_naming_field() {
        let fields = form_fields(&sample_schema());
        let err = build_args(&fields).unwrap_err();
        assert!(err.contains("query"), "err: {err}");
    }

    #[test]
    fn build_args_rejects_bad_values_and_enum() {
        let mut fields = form_fields(&sample_schema());
        set(&mut fields, "query", "hi");
        set(&mut fields, "limit", "ten");
        assert!(build_args(&fields).unwrap_err().contains("limit"));

        let mut fields = form_fields(&sample_schema());
        set(&mut fields, "query", "hi");
        set(&mut fields, "mode", "slow");
        let err = build_args(&fields).unwrap_err();
        assert!(err.contains("mode") && err.contains("fast"), "err: {err}");

        let mut fields = form_fields(&sample_schema());
        set(&mut fields, "query", "hi");
        set(&mut fields, "filter", "[1, 2]");
        assert!(build_args(&fields).unwrap_err().contains("filter"));

        let mut fields = form_fields(&sample_schema());
        set(&mut fields, "query", "hi");
        set(&mut fields, "verbose", "maybe");
        assert!(build_args(&fields).unwrap_err().contains("verbose"));
    }

    #[test]
    fn validate_args_checks_required_types_enum_and_allows_unknown() {
        let schema = sample_schema();
        assert!(validate_args(&schema, &json!({ "query": "x", "extra": 1 })).is_ok());
        assert!(validate_args(&schema, &json!({ "query": "x", "ratio": null })).is_ok());
        assert!(validate_args(&schema, &json!({}))
            .unwrap_err()
            .contains("query"));
        assert!(validate_args(&schema, &json!({ "query": null }))
            .unwrap_err()
            .contains("query"));
        assert!(validate_args(&schema, &json!({ "query": "x", "limit": "10" }))
            .unwrap_err()
            .contains("limit"));
        assert!(validate_args(&schema, &json!({ "query": "x", "limit": 2.5 }))
            .unwrap_err()
            .contains("limit"));
        assert!(validate_args(&schema, &json!({ "query": "x", "mode": "slow" }))
            .unwrap_err()
            .contains("mode"));
        assert!(validate_args(&schema, &json!(["not", "object"])).is_err());
    }

    #[test]
    fn call_record_line_is_single_line() {
        let rec = CallRecord {
            when: "12:00:01".to_string(),
            server: "fs".to_string(),
            tool: "read".to_string(),
            args_json: "{}".to_string(),
            ok: false,
            duration_ms: 42,
            decision: "approved".to_string(),
            result_preview: "line one\nline   two".to_string(),
        };
        assert_eq!(
            rec.line(),
            "[12:00:01] fs/read ERR 42ms (approved) line one line two"
        );
        let bare = CallRecord {
            decision: String::new(),
            result_preview: String::new(),
            ok: true,
            ..rec
        };
        assert_eq!(bare.line(), "[12:00:01] fs/read OK 42ms");
    }

    #[test]
    fn saved_tests_round_trip_and_tolerate_garbage() {
        let root = std::env::temp_dir().join(format!(
            "termed-mcp-utility-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        // Missing file loads as empty.
        assert!(load_saved_tests(&root).is_empty());
        assert_eq!(
            saved_tests_path(&root),
            root.join(".termed").join("mcp-tests.json")
        );
        let tests = vec![SavedTest {
            server: "fs".to_string(),
            tool: "read".to_string(),
            name: "readme".to_string(),
            args_json: "{\"path\":\"README.md\"}".to_string(),
        }];
        save_saved_tests(&root, &tests).unwrap();
        let loaded = load_saved_tests(&root);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].server, "fs");
        assert_eq!(loaded[0].args_json, "{\"path\":\"README.md\"}");
        // Garbage content loads as empty, never panics.
        std::fs::write(saved_tests_path(&root), "not json").unwrap();
        assert!(load_saved_tests(&root).is_empty());
        std::fs::write(saved_tests_path(&root), "{\"not\":\"array\"}").unwrap();
        assert!(load_saved_tests(&root).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn populated_state() -> UtilityState {
        let mut state = UtilityState::default();
        state.servers = vec![
            ServerInfo {
                name: "fs".to_string(),
                status: "connected".to_string(),
                enabled: true,
                ..ServerInfo::default()
            },
            ServerInfo {
                name: "web".to_string(),
                status: "failed".to_string(),
                enabled: true,
                ..ServerInfo::default()
            },
        ];
        state.tools = vec![
            ToolInfo {
                server: "fs".to_string(),
                name: "read_file".to_string(),
                description: "Read a file".to_string(),
                schema: sample_schema(),
                authority: "read".to_string(),
            },
            ToolInfo {
                server: "fs".to_string(),
                name: "write_file".to_string(),
                description: "Write a file".to_string(),
                schema: json!({ "type": "object", "properties": {} }),
                authority: "write".to_string(),
            },
            ToolInfo {
                server: "web".to_string(),
                name: "fetch".to_string(),
                description: "Fetch a URL".to_string(),
                schema: json!({ "type": "object", "properties": {} }),
                authority: "network".to_string(),
            },
        ];
        state.resources = vec![ResourceInfo {
            server: "fs".to_string(),
            uri: "file:///tmp/a.txt".to_string(),
            name: "a.txt".to_string(),
            mime: "text/plain".to_string(),
            description: "A text file".to_string(),
        }];
        state.prompts = vec![PromptInfo {
            server: "fs".to_string(),
            name: "summarize".to_string(),
            description: "Summarize text".to_string(),
            args: vec![PromptArg {
                name: "topic".to_string(),
                required: true,
                description: "What to summarize".to_string(),
            }],
        }];
        state
    }

    #[test]
    fn visible_items_filter_by_server_and_search() {
        let mut state = populated_state();
        assert_eq!(state.visible_tools().len(), 2);
        assert_eq!(state.visible_resources().len(), 1);
        assert_eq!(state.visible_prompts().len(), 1);
        state.search = "WRITE".to_string();
        assert_eq!(state.visible_tools().len(), 1);
        assert_eq!(state.selected_tool().unwrap().name, "write_file");
        state.search = "text file".to_string();
        assert_eq!(state.visible_resources().len(), 1);
        state.search = "zzz".to_string();
        assert!(state.visible_tools().is_empty());
        assert!(state.selected_tool().is_none());
        // Second server sees only its own tool.
        state.search.clear();
        state.server_sel = 1;
        assert_eq!(state.visible_tools().len(), 1);
        assert_eq!(state.selected_tool().unwrap().name, "fetch");
        // No servers at all: nothing visible.
        state.servers.clear();
        assert!(state.visible_tools().is_empty());
        assert!(state.selected_server().is_none());
    }

    #[test]
    fn item_count_per_tab() {
        let mut state = populated_state();
        state.tab = UtilityTab::Tools;
        assert_eq!(state.item_count(), 2);
        state.tab = UtilityTab::Resources;
        assert_eq!(state.item_count(), 1);
        state.tab = UtilityTab::Prompts;
        assert_eq!(state.item_count(), 1);
        state.tab = UtilityTab::Log;
        assert_eq!(state.item_count(), 0);
        state.tab = UtilityTab::Config;
        assert_eq!(state.item_count(), 2);
    }

    #[test]
    fn header_line_uses_real_data() {
        let mut state = populated_state();
        assert_eq!(
            state.header_line(),
            "MCP: 1/2 servers up · 3 tools · 0 calls · 0.0% errors"
        );
        for ok in [true, true, true, false] {
            state.push_history(
                CallRecord {
                    when: "now".to_string(),
                    server: "fs".to_string(),
                    tool: "read_file".to_string(),
                    args_json: "{}".to_string(),
                    ok,
                    duration_ms: 1,
                    decision: String::new(),
                    result_preview: String::new(),
                },
                100,
            );
        }
        assert_eq!(
            state.header_line(),
            "MCP: 1/2 servers up · 3 tools · 4 calls · 25.0% errors"
        );
    }

    #[test]
    fn clamp_pulls_selections_into_bounds() {
        let mut state = populated_state();
        state.server_sel = 99;
        state.item_sel = 99;
        state.form_sel = 99;
        state.result_text = "a\nb".to_string();
        state.result_scroll = 99;
        state.clamp();
        assert_eq!(state.server_sel, 1);
        // Item count follows the clamped server (web has one tool).
        assert_eq!(state.item_sel, 0);
        assert_eq!(state.form_sel, 0);
        assert_eq!(state.result_scroll, 1);
        let mut empty = UtilityState::default();
        empty.server_sel = 5;
        empty.item_sel = 5;
        empty.clamp();
        assert_eq!(empty.server_sel, 0);
        assert_eq!(empty.item_sel, 0);
    }

    #[test]
    fn rebuild_form_and_current_args_form_mode() {
        let mut state = populated_state();
        state.rebuild_form();
        assert_eq!(state.form.len(), 7);
        assert_eq!(state.form_sel, 0);
        // Defaults seeded into raw text even though `query` is still empty.
        assert!(state.raw_text.contains("\"limit\": 10"), "{}", state.raw_text);
        // Required field empty: current_args errors naming it.
        assert!(state.current_args().unwrap_err().contains("query"));
        set(&mut state.form, "query", "hello");
        let args = state.current_args().unwrap();
        assert_eq!(args["query"], json!("hello"));
        assert_eq!(args["limit"], json!(10));
    }

    #[test]
    fn rebuild_form_prompts_tab_uses_prompt_args() {
        let mut state = populated_state();
        state.tab = UtilityTab::Prompts;
        state.rebuild_form();
        assert_eq!(state.form.len(), 1);
        assert_eq!(state.form[0].name, "topic");
        assert_eq!(state.form[0].ty, "string");
        assert!(state.form[0].required);
        assert!(state.current_args().unwrap_err().contains("topic"));
        state.form[0].value = "rust".to_string();
        assert_eq!(state.current_args().unwrap()["topic"], json!("rust"));
    }

    #[test]
    fn current_args_raw_mode_parses_and_validates() {
        let mut state = populated_state();
        state.rebuild_form();
        state.raw_json = true;
        state.raw_text = "{\"query\": \"hi\", \"limit\": 3}".to_string();
        let args = state.current_args().unwrap();
        assert_eq!(args["limit"], json!(3));
        state.raw_text = "not json".to_string();
        assert!(state.current_args().unwrap_err().contains("invalid JSON"));
        state.raw_text = "[1]".to_string();
        assert!(state.current_args().is_err());
        state.raw_text = "{\"limit\": \"x\"}".to_string();
        assert!(state.current_args().is_err()); // missing query / bad limit
        state.raw_text = String::new();
        assert!(state.current_args().unwrap_err().contains("query"));
    }

    #[test]
    fn push_history_caps_oldest_first() {
        let mut state = UtilityState::default();
        for i in 0..5 {
            state.push_history(
                CallRecord {
                    when: i.to_string(),
                    server: "fs".to_string(),
                    tool: "read".to_string(),
                    args_json: "{}".to_string(),
                    ok: true,
                    duration_ms: 0,
                    decision: String::new(),
                    result_preview: String::new(),
                },
                3,
            );
        }
        let whens: Vec<&str> = state.history.iter().map(|r| r.when.as_str()).collect();
        assert_eq!(whens, ["2", "3", "4"]);
        state.push_history(state.history[0].clone(), 0);
        assert!(state.history.is_empty());
    }

    #[test]
    fn pretty_json_and_template_config() {
        assert_eq!(pretty_json("{\"a\":1}"), "{\n  \"a\": 1\n}");
        assert_eq!(pretty_json("plain text"), "plain text");
        let template = template_config();
        let parsed: Value = serde_json::from_str(template).unwrap();
        assert!(parsed.get("mcpServers").is_some());
        assert!(template.contains("secret"));
        assert!(template.contains("${"));
    }

    #[test]
    fn default_state_is_empty_and_on_tools() {
        let state = UtilityState::default();
        assert_eq!(state.tab, UtilityTab::Tools);
        assert_eq!(state.focus, UtilityFocus::Servers);
        assert!(state.servers.is_empty() && state.tools.is_empty());
        assert_eq!(state.item_count(), 0);
        assert_eq!(
            state.header_line(),
            "MCP: 0/0 servers up · 0 tools · 0 calls · 0.0% errors"
        );
    }
}
