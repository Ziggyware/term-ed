//! Host side of MCP: what term-ed answers when a server asks *us* for
//! something — sampling (LLM completion), roots, elicitation.
//!
//! Sampling is triple-gated before any provider is touched: a provider
//! callback must be installed (none = honest refusal), the user approver
//! must accept (default: deny), and both the cent budget
//! (`core::mcp_hub::SamplingPolicy`) and the token ledger must cover the
//! estimate. Actual provider-reported usage is charged after the call.
//! Elicitation params are validated against the flat-primitive schema
//! rules before any handler sees them; no handler = `decline`.

use std::path::Path;

use serde_json::{Value, json};

use crate::core::mcp_hub::{
    ElicitationField, ElicitationFieldType, ElicitationRequest, RootEntry, SamplingLedger,
    SamplingPolicy, estimate_tokens, validate_roots,
};
use crate::mcp::authority::{AuthorityGate, SamplingGateInput};
use crate::mcp::client::McpHost;

/// One sampling completion request, normalized from `sampling/createMessage`.
#[derive(Debug, Clone)]
pub struct SamplingRequest {
    pub server: String,
    /// Flattened `role: text` transcript (image/audio blocks noted, not sent).
    pub transcript: String,
    pub system_prompt: Option<String>,
    pub max_tokens: u64,
    /// Model hints from `modelPreferences.hints`, in preference order.
    pub model_hints: Vec<String>,
    pub temperature: Option<f64>,
}

/// What a provider returns: text plus usage for budget accounting.
#[derive(Debug, Clone)]
pub struct SamplingResponse {
    pub text: String,
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

pub type SamplingProvider =
    Box<dyn FnMut(&SamplingRequest) -> Result<SamplingResponse, String> + Send>;
pub type SamplingApprover = Box<dyn FnMut(&SamplingRequest, u64) -> bool + Send>;
/// Returns `Some(answers)` to accept, `None` to decline.
pub type ElicitationHandler =
    Box<dyn FnMut(&str, &ElicitationRequest) -> Option<Vec<(String, String)>> + Send>;

pub struct ProviderHost {
    provider: Option<SamplingProvider>,
    approver: SamplingApprover,
    elicitation: Option<ElicitationHandler>,
    pub policy: SamplingPolicy,
    /// Per-server sampling budget overrides (cents) from config;
    /// absent = `policy.per_server_budget_cents`.
    pub per_server_budgets: std::collections::HashMap<String, u64>,
    pub ledger: SamplingLedger,
    /// Cents charged per 1k tokens for pre-flight estimates (0 = free/local).
    pub cents_per_1k_tokens: u64,
    roots: Vec<RootEntry>,
    current_server: String,
    pub sampling_log: Vec<String>,
    /// UE-387: lattice gate every sampling request is routed through
    /// (classification, ceiling/scoped grant, decision log).
    pub sampling_authority: AuthorityGate,
}

impl Default for ProviderHost {
    fn default() -> Self {
        Self {
            provider: None,
            approver: Box::new(|_, _| false),
            elicitation: None,
            policy: SamplingPolicy::default(),
            per_server_budgets: std::collections::HashMap::new(),
            ledger: SamplingLedger::default(),
            cents_per_1k_tokens: 0,
            roots: Vec::new(),
            current_server: String::new(),
            sampling_log: Vec::new(),
            sampling_authority: AuthorityGate::default(),
        }
    }
}

impl ProviderHost {
    pub fn with_provider(mut self, provider: SamplingProvider) -> Self {
        self.provider = Some(provider);
        self
    }
    pub fn with_approver(mut self, approver: SamplingApprover) -> Self {
        self.approver = approver;
        self
    }
    pub fn with_elicitation(mut self, handler: ElicitationHandler) -> Self {
        self.elicitation = Some(handler);
        self
    }
    /// Advertise the workspace (and any extra absolute paths) as roots.
    pub fn with_roots(mut self, paths: &[&Path]) -> Result<Self, String> {
        let mut roots = Vec::new();
        for path in paths {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "workspace".into());
            roots.push(RootEntry::from_path(&path.to_string_lossy(), &name)?);
        }
        self.roots = validate_roots(roots)?;
        Ok(self)
    }
    pub fn has_provider(&self) -> bool {
        self.provider.is_some()
    }
    /// Install/replace the sampling provider after construction
    /// (builtin_agent installs once its provider is configured).
    pub fn set_provider(&mut self, provider: SamplingProvider) {
        self.provider = Some(provider);
    }
    pub fn set_approver(&mut self, approver: SamplingApprover) {
        self.approver = approver;
    }
    /// Prompt/authority surface rendering for both surfaces: provider
    /// state, roots, budgets, decision log, sampling log tail.
    pub fn surface_lines(&self) -> Vec<String> {
        let mut lines = vec![
            format!(
                "sampling provider: {}",
                if self.has_provider() { "installed" } else { "not installed (refused honestly)" }
            ),
            format!("roots advertised: {}", self.roots.len()),
            format!(
                "sampling budget: {} cents/server, approval required: {}",
                self.policy.per_server_budget_cents, self.policy.require_approval
            ),
        ];
        lines.extend(self.sampling_decision_lines());
        lines.extend(self.sampling_log.iter().rev().take(8).cloned());
        lines
    }
    pub fn with_sampling_authority(mut self, gate: AuthorityGate) -> Self {
        self.sampling_authority = gate;
        self
    }
    /// UE-387 decision-log lines for both surfaces (authority summary
    /// plus every sampling allow/deny entry).
    pub fn sampling_decision_lines(&self) -> Vec<String> {
        let mut lines = self.sampling_authority.summary_lines();
        lines.extend(
            self.sampling_authority
                .decision_log()
                .iter()
                .map(|entry| format!("  {entry}")),
        );
        lines
    }
}

fn parse_sampling_request(server: &str, params: &Value) -> Result<SamplingRequest, String> {
    let messages = params
        .get("messages")
        .and_then(Value::as_array)
        .ok_or("sampling: messages array required")?;
    if messages.is_empty() || messages.len() > 256 {
        return Err("sampling: messages must have 1..=256 entries".into());
    }
    let mut transcript = String::new();
    for message in messages {
        let role = message
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("user");
        // Content may be one block or an array of blocks.
        let blocks: Vec<Value> = match message.get("content") {
            Some(Value::Array(items)) => items.clone(),
            Some(other) => vec![other.clone()],
            None => Vec::new(),
        };
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    let text = block
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    transcript.push_str(&format!("{role}: {text}\n"));
                }
                Some(other) => {
                    transcript.push_str(&format!("{role}: [{other} content omitted]\n"));
                }
                None => {}
            }
        }
    }
    if transcript.trim().is_empty() {
        return Err("sampling: no text content in messages".into());
    }
    let model_hints = params
        .pointer("/modelPreferences/hints")
        .and_then(Value::as_array)
        .map(|hints| {
            hints
                .iter()
                .filter_map(|h| h.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Ok(SamplingRequest {
        server: server.to_string(),
        transcript,
        system_prompt: params
            .get("systemPrompt")
            .and_then(Value::as_str)
            .map(str::to_string),
        max_tokens: params
            .get("maxTokens")
            .and_then(Value::as_u64)
            .unwrap_or(1024)
            .min(128_000),
        model_hints,
        temperature: params.get("temperature").and_then(Value::as_f64),
    })
}

/// Parse `elicitation/create` params into the validated core type.
pub fn parse_elicitation(params: &Value) -> Result<ElicitationRequest, String> {
    let message = params
        .get("message")
        .and_then(Value::as_str)
        .ok_or("elicitation: message required")?;
    let schema = params
        .get("requestedSchema")
        .ok_or("elicitation: requestedSchema required")?;
    if schema.get("type").and_then(Value::as_str) != Some("object") {
        return Err("elicitation: requestedSchema must be an object schema".into());
    }
    let required: Vec<String> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|r| {
            r.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let mut fields = Vec::new();
    if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
        for (name, spec) in properties {
            let field_type = match spec.get("type").and_then(Value::as_str) {
                Some("string") => ElicitationFieldType::String,
                Some("number") => ElicitationFieldType::Number,
                Some("integer") => ElicitationFieldType::Integer,
                Some("boolean") => ElicitationFieldType::Boolean,
                other => {
                    return Err(format!(
                        "elicitation field {name}: unsupported type {other:?} (flat primitives only)"
                    ));
                }
            };
            fields.push(ElicitationField {
                name: name.clone(),
                field_type,
                required: required.iter().any(|r| r == name),
                enum_values: spec
                    .get("enum")
                    .and_then(Value::as_array)
                    .map(|e| {
                        e.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default(),
            });
        }
    }
    ElicitationRequest::validate(message, fields)
}

impl McpHost for ProviderHost {
    fn set_current_server(&mut self, server: &str) {
        self.current_server = server.to_string();
    }

    fn sampling(&mut self, params: &Value) -> Result<Value, String> {
        let server = if self.current_server.is_empty() {
            "unknown".to_string()
        } else {
            self.current_server.clone()
        };
        let request = parse_sampling_request(&server, params)?;
        if self.provider.is_none() {
            self.sampling_log.push(format!(
                "{server}: sampling refused (no provider installed)"
            ));
            return Err("sampling not enabled: no provider installed in term-ed".into());
        }
        let est_tokens = estimate_tokens(&request.transcript)
            + request
                .system_prompt
                .as_deref()
                .map(estimate_tokens)
                .unwrap_or(0)
            + request.max_tokens;
        let est_cents = est_tokens.saturating_mul(self.cents_per_1k_tokens) / 1000;
        let model = request
            .model_hints
            .first()
            .cloned()
            .unwrap_or_else(|| "default".into());
        // Effective budget: per-server override wins. $0 = sampling
        // off for this server even on a free provider (config text).
        let effective_budget = self
            .per_server_budgets
            .get(&server)
            .copied()
            .unwrap_or(self.policy.per_server_budget_cents);
        if effective_budget == 0 {
            let message =
                format!("{server}: sampling budget is 0c in config (sampling off)");
            self.sampling_log.push(message.clone());
            return Err(message);
        }
        let mut policy = self.policy.clone();
        policy.per_server_budget_cents = effective_budget;
        let approved = (self.approver)(&request, est_cents);
        // UE-387: one composed lattice decision (approval, allowlist,
        // cent + token budgets, ceiling/scoped grant) with a typed
        // deny reason and a decision-log entry either way.
        let decision = self.sampling_authority.authorize_sampling(
            &SamplingGateInput {
                server: server.clone(),
                model: model.clone(),
                est_tokens,
                est_cents,
                approved,
                provider_installed: true,
            },
            &policy,
            &self.ledger,
        );
        if let Some(reason) = &decision.deny {
            let message = format!("{server}: {}", reason.label());
            self.sampling_log.push(message.clone());
            return Err(message);
        }
        let provider = self.provider.as_mut().expect("checked above");
        let response = provider(&request)?;
        let actual_tokens = response.input_tokens + response.output_tokens;
        let actual_cents = actual_tokens.saturating_mul(self.cents_per_1k_tokens) / 1000;
        self.policy.record_spend(&server, actual_cents);
        self.ledger.record(&server, actual_tokens);
        self.sampling_log.push(format!(
            "{server}: sampling ok model={} tokens={actual_tokens} cents={actual_cents}",
            response.model
        ));
        Ok(json!({
            "role": "assistant",
            "content": { "type": "text", "text": response.text },
            "model": response.model,
            "stopReason": "endTurn"
        }))
    }

    fn roots(&mut self) -> Value {
        json!({
            "roots": self.roots.iter().map(|r| json!({
                "uri": r.uri, "name": r.name
            })).collect::<Vec<_>>()
        })
    }

    fn elicitation(&mut self, params: &Value) -> Result<Value, String> {
        let request = parse_elicitation(params)?;
        let Some(handler) = self.elicitation.as_mut() else {
            return Ok(json!({ "action": "decline" }));
        };
        let server = self.current_server.clone();
        match handler(&server, &request) {
            None => Ok(json!({ "action": "decline" })),
            Some(answers) => {
                request.validate_response(&answers)?;
                let mut content = serde_json::Map::new();
                for field in &request.fields {
                    let Some((_, value)) = answers.iter().find(|(n, _)| n == &field.name) else {
                        continue;
                    };
                    let coerced = match field.field_type {
                        ElicitationFieldType::String => json!(value),
                        ElicitationFieldType::Number => {
                            json!(value.parse::<f64>().unwrap_or_default())
                        }
                        ElicitationFieldType::Integer => {
                            json!(value.parse::<i64>().unwrap_or_default())
                        }
                        ElicitationFieldType::Boolean => json!(value == "true"),
                    };
                    content.insert(field.name.clone(), coerced);
                }
                Ok(json!({ "action": "accept", "content": content }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> Value {
        json!({
            "messages": [{ "role": "user", "content": { "type": "text", "text": "hi" } }],
            "maxTokens": 100,
            "modelPreferences": { "hints": [{ "name": "fast-model" }] }
        })
    }

    #[test]
    fn sampling_refuses_without_provider() {
        let mut host = ProviderHost::default();
        host.set_current_server("fs");
        assert!(host.sampling(&params()).is_err());
    }

    #[test]
    fn sampling_gates_and_accounts() {
        let mut host = ProviderHost::default()
            .with_provider(Box::new(|req: &SamplingRequest| {
                assert_eq!(req.model_hints, vec!["fast-model".to_string()]);
                Ok(SamplingResponse {
                    text: "hello".into(),
                    model: "fast-model".into(),
                    input_tokens: 10,
                    output_tokens: 5,
                })
            }))
            .with_approver(Box::new(|_, _| true));
        host.set_current_server("fs");
        // Budgets still zero: refused before provider.
        assert!(host.sampling(&params()).is_err());
        host.policy = SamplingPolicy::new(100, true);
        host.ledger.per_server_token_cap = 10_000;
        host.cents_per_1k_tokens = 100;
        let out = host.sampling(&params()).unwrap();
        assert_eq!(out["content"]["text"], json!("hello"));
        assert_eq!(host.ledger.used_for("fs"), 15);
        assert_eq!(host.policy.spent_for("fs"), 1); // 15 tok * 100c/1k = 1c
    }

    #[test]
    fn elicitation_parse_and_decline() {
        let mut host = ProviderHost::default();
        let out = host
            .elicitation(&json!({
                "message": "Name?",
                "requestedSchema": {
                    "type": "object",
                    "properties": { "name": { "type": "string" } },
                    "required": ["name"]
                }
            }))
            .unwrap();
        assert_eq!(out["action"], json!("decline"));
        assert!(
            parse_elicitation(&json!({
                "message": "x",
                "requestedSchema": { "type": "object",
                    "properties": { "nested": { "type": "object" } } }
            }))
            .is_err()
        );
    }

    #[test]
    fn roots_advertised() {
        let mut host = ProviderHost::default()
            .with_roots(&[Path::new("/home/u/proj")])
            .unwrap();
        assert_eq!(
            host.roots()["roots"][0]["uri"],
            json!("file:///home/u/proj")
        );
    }

    #[test]
    fn sampling_decision_logged_in_authority_gate() {
        let mut host = ProviderHost::default()
            .with_provider(Box::new(|_: &SamplingRequest| {
                Ok(SamplingResponse {
                    text: "ok".into(),
                    model: "fast-model".into(),
                    input_tokens: 4,
                    output_tokens: 2,
                })
            }))
            .with_approver(Box::new(|_, _| true));
        host.set_current_server("fs");
        host.policy = SamplingPolicy::new(100, true);
        host.ledger.per_server_token_cap = 10_000;
        assert!(host.sampling(&params()).is_ok());
        let lines = host.sampling_decision_lines();
        assert!(lines.iter().any(|l| l.contains("fs__sampling")));
        assert!(lines.iter().any(|l| l.contains("allow")));
    }
    #[test]
    fn per_server_budget_override_and_zero_off() {
        let mut host = ProviderHost::default()
            .with_provider(Box::new(|_: &SamplingRequest| {
                Ok(SamplingResponse {
                    text: "ok".into(),
                    model: "fast-model".into(),
                    input_tokens: 4,
                    output_tokens: 2,
                })
            }))
            .with_approver(Box::new(|_, _| true));
        host.policy = SamplingPolicy::new(100, true);
        host.ledger.per_server_token_cap = 10_000;
        host.set_current_server("fs");
        // Explicit per-server $0 = off even though global allows.
        host.per_server_budgets.insert("fs".into(), 0);
        assert!(host.sampling(&params()).is_err());
        host.per_server_budgets.insert("fs".into(), 50);
        assert!(host.sampling(&params()).is_ok());
        assert!(host.surface_lines().iter().any(|l| l.contains("installed")));
    }

}
