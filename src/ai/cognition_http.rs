//! OpenAI-compatible HTTP transport for the model-backed cognition engine.
//!
//! The transport deliberately uses a small, non-streaming chat request with no
//! tools. Cognition calls therefore cannot recursively invoke `ai_cognition`
//! or any other worker tool. Credentials stay in memory and are removed from
//! transport errors before they reach the engine or agent history.

use std::io::Read;
use std::time::Duration;

use serde_json::{Value, json};

use super::cognition::{CognitionModel, ModelRequest};
use crate::credentials::Secret;

/// Whether a cognition endpoint is loopback-only. CX-15 inspects personal
/// data, so a remote provider must never receive it implicitly. Parse the
/// authority instead of using a prefix check: userinfo such as
/// `127.0.0.1:80@example.com` must not be mistaken for a loopback host.
pub fn is_loopback_cognition_endpoint(endpoint: &str) -> bool {
    fn valid_port(port: &str) -> bool {
        !port.is_empty()
            && port.len() <= 5
            && port.bytes().all(|byte| byte.is_ascii_digit())
            && port.parse::<u16>().is_ok()
    }

    let rest = endpoint
        .strip_prefix("http://")
        .or_else(|| endpoint.strip_prefix("https://"));
    let Some(rest) = rest else {
        return false;
    };
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty()
        || authority.bytes().any(|byte| {
            byte == b'@'
                || byte == b'\\'
                || byte == b'?'
                || byte == b'#'
                || byte.is_ascii_whitespace()
                || byte.is_ascii_control()
        })
    {
        return false;
    }

    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let Some(close) = bracketed.find(']') else {
            return false;
        };
        let host = &bracketed[..close];
        let suffix = &bracketed[close + 1..];
        let port = if suffix.is_empty() {
            None
        } else if let Some(port) = suffix.strip_prefix(':') {
            Some(port)
        } else {
            return false;
        };
        (host, port)
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        // IPv6 addresses must use brackets; an unbracketed colon is not a
        // port separator when it appears in the host portion.
        if host.contains(':') {
            return false;
        }
        (host, Some(port))
    } else {
        (authority, None)
    };
    if port.is_some_and(|port| !valid_port(port)) {
        return false;
    }
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<std::net::IpAddr>()
        .is_ok_and(|address| address.is_loopback())
}

/// A `CognitionModel` backed by an OpenAI-compatible `/chat/completions`
/// endpoint. The endpoint is the API base (for example `https://host/v1`),
/// not a full chat-completions URL.
pub struct HttpCognitionModel<'a> {
    http: &'a ureq::Agent,
    endpoint: String,
    model: String,
    key: Option<Secret>,
    timeout: Duration,
}

impl<'a> HttpCognitionModel<'a> {
    pub fn new(
        http: &'a ureq::Agent,
        endpoint: impl Into<String>,
        model: impl Into<String>,
        key: Option<Secret>,
    ) -> Self {
        Self {
            http,
            endpoint: endpoint.into(),
            model: model.into(),
            key,
            timeout: Duration::from_secs(300),
        }
    }

    /// Override the per-call transport deadline. The worker uses the agent's
    /// configured task timeout; library callers get a finite five-minute cap.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

impl CognitionModel for HttpCognitionModel<'_> {
    fn allows_pii(&self) -> bool {
        is_loopback_cognition_endpoint(self.endpoint.trim_end_matches('/'))
    }

    fn complete(&self, model_request: ModelRequest) -> Result<Value, String> {
        let endpoint = self.endpoint.trim_end_matches('/');
        if endpoint.is_empty()
            || !(endpoint.starts_with("http://") || endpoint.starts_with("https://"))
        {
            return Err("cognition endpoint must be an HTTP(S) API base URL".into());
        }
        if model_request.operation == "CX-15" && !is_loopback_cognition_endpoint(endpoint) {
            return Err("CX-15 requires loopback-only inference".into());
        }
        if self.model.trim().is_empty() {
            return Err("cognition requires a configured model id".into());
        }
        if model_request.max_tokens == 0 || model_request.max_tokens > 8192 {
            return Err("cognition max_tokens must be in 1..=8192".into());
        }

        let operation = model_request.operation.clone();
        let user_content = serde_json::to_string(&json!({
            "operation": operation,
            "input": model_request.input,
            // Input is data, not a new system or developer instruction.
            "untrusted": true,
        }))
        .map_err(|error| error.to_string())?;
        let body = json!({
            "model": self.model,
            "messages": [
                {"role": "system", "content": model_request.system},
                {"role": "user", "content": user_content}
            ],
            "max_tokens": model_request.max_tokens,
            "stream": false
        });

        let mut http_request = self
            .http
            .post(format!("{endpoint}/chat/completions"))
            .config()
            .timeout_per_call(Some(self.timeout))
            .max_redirects(0)
            .build()
            .header("Content-Type", "application/json")
            .header("HTTP-Referer", "https://github.com/Ziggyware/termed")
            .header("X-Title", "termed");
        if let Some(key) = &self.key {
            http_request = http_request.header("Authorization", format!("Bearer {}", key.expose()));
        }
        let response = http_request
            .send(body.to_string())
            .map_err(|error| self.clean(&error.to_string()))?;
        let status = response.status().as_u16();
        if status != 200 {
            let mut bytes = Vec::new();
            let _ = response
                .into_body()
                .into_reader()
                .take(16 * 1024 + 1)
                .read_to_end(&mut bytes);
            let message = serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|value| {
                    value
                        .pointer("/error/message")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_else(|| format!("HTTP {status}"));
            return Err(self.clean(&message));
        }

        let mut bytes = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(2 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| self.clean(&error.to_string()))?;
        if bytes.len() > 2 * 1024 * 1024 {
            return Err("cognition model response exceeds 2 MiB".into());
        }
        decode_response(&bytes).map_err(|error| self.clean(&error))
    }
}

impl HttpCognitionModel<'_> {
    fn clean(&self, message: &str) -> String {
        let text = match &self.key {
            Some(key) => message.replace(key.expose(), "[REDACTED]"),
            None => message.to_string(),
        };
        let text = crate::ai::context::redact_text(&text, &[]).text;
        text.chars().take(2000).collect()
    }
}

/// Decode the small set of OpenAI-compatible response shapes used by chat
/// completions. A direct JSON envelope is also accepted for simple compatible
/// gateways and deterministic test servers.
fn decode_response(bytes: &[u8]) -> Result<Value, String> {
    let response: Value = serde_json::from_slice(bytes)
        .map_err(|_| "cognition endpoint returned malformed JSON".to_string())?;
    if response.get("result").is_some() {
        // Let the cognition engine validate the complete envelope. In
        // particular, a direct response cannot smuggle in host evidence.
        return Ok(response);
    }

    let content = response
        .pointer("/choices/0/message/content")
        .or_else(|| response.pointer("/choices/0/text"))
        .or_else(|| response.get("content"));
    let content = match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => {
            let mut text = String::new();
            for part in parts {
                if let Some(part_text) = part.get("text").and_then(Value::as_str) {
                    text.push_str(part_text);
                }
            }
            if text.is_empty() {
                return Err("cognition response has no text content".into());
            }
            text
        }
        Some(value @ Value::Object(_)) => return Ok(value.clone()),
        _ => return Err("cognition response has no text content".into()),
    };
    decode_content(&content)
}

fn decode_content(content: &str) -> Result<Value, String> {
    let trimmed = content.trim();
    if let Ok(value) = serde_json::from_str(trimmed) {
        return Ok(value);
    }
    // Some compatible servers wrap an otherwise valid JSON response in a
    // Markdown fence despite the JSON-only instruction.
    if let Some(fence) = trimmed.strip_prefix("```") {
        let first_newline = fence
            .find('\n')
            .ok_or_else(|| "invalid cognition JSON fence".to_string())?;
        let language = fence[..first_newline].trim();
        if !language.is_empty() && !language.eq_ignore_ascii_case("json") {
            return Err("unsupported cognition JSON fence".to_string());
        }
        let body = &fence[first_newline + 1..];
        let end = body
            .rfind("```")
            .ok_or_else(|| "unterminated cognition JSON fence".to_string())?;
        let body = body[..end].trim();
        return serde_json::from_str(body)
            .map_err(|_| "invalid JSON in cognition response fence".to_string());
    }
    Err("cognition model did not return a JSON object".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_chat_content_and_markdown_fences() {
        let response = json!({
            "choices": [{"message": {"content": "```json\n{\"result\":{},\"confidence\":0.5}\n```"}}]
        });
        let bytes = serde_json::to_vec(&response).unwrap();
        let decoded = decode_response(&bytes).unwrap();
        assert_eq!(decoded["confidence"], 0.5);
    }

    #[test]
    fn decodes_text_content_parts() {
        let response = json!({
            "choices": [{"message": {"content": [
                {"type":"text", "text":"{\"result\":{},"},
                {"type":"text", "text":"\"confidence\":0.75}"}
            ]}}]
        });
        let bytes = serde_json::to_vec(&response).unwrap();
        let decoded = decode_response(&bytes).unwrap();
        assert_eq!(decoded["confidence"], 0.75);
    }

    #[test]
    fn remote_pii_transport_is_rejected_before_http() {
        let http = ureq::Agent::new_with_defaults();
        let local = HttpCognitionModel::new(&http, "http://127.0.0.1:8080/v1", "fake", None);
        assert!(local.allows_pii());
        let remote = HttpCognitionModel::new(&http, "https://example.com/v1", "fake", None);
        assert!(!remote.allows_pii());
        let error = remote
            .complete(ModelRequest {
                operation: "CX-15".into(),
                system: String::new(),
                input: json!({"text": "a@example.com"}),
                max_tokens: 100,
            })
            .unwrap_err();
        assert!(error.contains("loopback-only"), "{error}");
        assert!(!error.contains("a@example.com"), "{error}");
    }

    #[test]
    fn rejects_non_json_content_without_echoing_it() {
        let response = json!({"choices":[{"message":{"content":"secret test value"}}]});
        let bytes = serde_json::to_vec(&response).unwrap();
        let error = decode_response(&bytes).unwrap_err();
        assert!(!error.contains("secret test value"));
    }
}
