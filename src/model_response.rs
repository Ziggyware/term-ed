//! Bounded OpenAI-compatible response assembly for the built-in agent.
//!
//! Providers disagree on tool-call shapes. Some return complete, unindexed
//! calls (and occasionally object arguments), local models emit textual
//! `<tool_call>` blocks, and conventional streaming providers return indexed
//! string fragments. All of them assemble here.

use std::collections::HashSet;

use serde_json::Value;

pub(crate) type ToolCall = (String, String, String);

#[derive(Debug)]
pub(crate) struct ResponseError {
    pub message: String,
    pub status: u16,
}

impl ResponseError {
    fn bad_gateway(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status: 502,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct ResponseUpdate {
    pub content: Option<String>,
    pub reasoning: Option<String>,
    pub used: Option<u64>,
}

#[derive(Default)]
pub(crate) struct ModelResponse {
    content: String,
    // None is an unused indexed slot; Some also records an otherwise-empty
    // fragment, so a malformed call cannot disappear at the end of a stream.
    calls: Vec<Option<ToolCall>>,
    finished: bool,
    allow_truncation: bool,
    /// The stream stopped because the output budget ran out. Only local
    /// inference allows that to pass: a partial answer plus a note is better
    /// than failing the turn, and slow on-device models rarely reach a stop
    /// token. Providers keep failing loudly so a truncated tool call is
    /// never executed.
    truncated: bool,
}

impl ModelResponse {
    /// Consume an SSE event or an entire non-streaming chat completion.
    pub fn push(&mut self, value: &Value) -> Result<ResponseUpdate, ResponseError> {
        if let Some(error) = value.get("error") {
            return Err(ResponseError::bad_gateway(
                error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Model error"),
            ));
        }
        let mut update = ResponseUpdate {
            used: value
                .get("usage")
                .filter(|usage| !usage.is_null())
                .map(|usage| {
                    usage
                        .get("total_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                }),
            ..Default::default()
        };
        let Some(choice) = value.pointer("/choices/0") else {
            return Ok(update);
        };
        // A valid finish event need not include a delta at all.
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            if reason == "length" || reason == "content_filter" {
                if self.allow_truncation && reason == "length" && self.calls.is_empty() {
                    self.truncated = true;
                    self.finished = true;
                    return Ok(update);
                }
                // Merge this event's own tool-call fragments before
                // failing: a length finish often rides with the last
                // fragment, and salvage (below) should see every byte
                // the provider actually sent.
                if reason == "length"
                    && let Some(delta) = choice
                        .get("delta")
                        .filter(|v| v.is_object())
                        .or_else(|| choice.get("message").filter(|v| v.is_object()))
                {
                    let _ = merge_tool_calls(&mut self.calls, delta);
                }
                return Err(ResponseError {
                    message: format!(
                        "Model stopped with {reason}; partial tool calls were not executed. Adjust the output budget or task."
                    ),
                    status: 413,
                });
            }
            self.finished = true;
        }
        let delta = choice
            .get("delta")
            .filter(|v| v.is_object())
            .or_else(|| choice.get("message").filter(|v| v.is_object()));
        let Some(delta) = delta else {
            return Ok(update);
        };
        update.reasoning = delta
            .get("reasoning_content")
            .or_else(|| delta.get("reasoning"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if let Some(content) = delta
            .get("content")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            self.content.push_str(content);
            update.content = Some(content.to_string());
        }
        merge_tool_calls(&mut self.calls, delta).map_err(ResponseError::bad_gateway)?;
        Ok(update)
    }

    pub fn done(&mut self) {
        self.finished = true;
    }

    /// Accept a `length` finish with no tool calls as a (shorter) answer.
    pub fn allow_truncation(&mut self, allow: bool) {
        self.allow_truncation = allow;
    }

    /// Whether the answer was cut short by the output budget.
    pub fn was_truncated(&self) -> bool {
        self.truncated
    }

    /// Partial text accumulated so far while streaming.
    pub fn partial_content(&self) -> &str {
        &self.content
    }

    /// Recover a partial `write_file` from the calls accumulated before a
    /// length stop. Only the FIRST call is eligible, and only when its
    /// path is fully formed and some content arrived: the write is then
    /// safe to execute as-is (it creates the file with the received
    /// prefix), and the caller instructs the model to continue the file
    /// with append_file from the exact tail. Anything else — a different
    /// first call, a cut path, no content — is not salvageable and keeps
    /// the discard-and-retry behavior.
    pub fn salvage_write(&self) -> Option<SalvagedWrite> {
        let call = self.calls.iter().flatten().next()?;
        if call.1 != "write_file" {
            return None;
        }
        let args = &call.2;
        // Non-streaming shape: the arguments arrived whole.
        if let Ok(v) = serde_json::from_str::<Value>(args) {
            let path = v.get("path").and_then(Value::as_str)?;
            let content = v.get("content").and_then(Value::as_str)?;
            if path.is_empty() || content.is_empty() {
                return None;
            }
            return Some(SalvagedWrite {
                path: path.to_string(),
                chars: content.chars().count(),
                content: content.to_string(),
            });
        }
        salvage_truncated_write(args)
    }

    pub fn finish(self) -> Result<(String, Vec<ToolCall>), ResponseError> {
        if !self.finished {
            return Err(ResponseError::bad_gateway(
                "Model stream ended before a completion marker; no partial tool calls were executed",
            ));
        }
        let calls: Vec<_> = self.calls.into_iter().flatten().collect();
        let (content, calls) = match textual_tool_calls(&self.content) {
            Some(parsed) if calls.is_empty() => parsed,
            _ => (self.content, calls),
        };
        if calls.iter().any(|call| call.1.is_empty()) {
            return Err(ResponseError::bad_gateway(
                "Model returned a tool call without a function name; no tool calls were executed",
            ));
        }
        if calls.is_empty() && content.trim().is_empty() {
            return Err(ResponseError::bad_gateway(
                "Model returned neither an answer nor tool calls",
            ));
        }
        Ok((content, calls))
    }
}

/// Some upstreams leak their native tool-call markup into `content` instead of
/// `tool_calls`: JSON bodies (Hermes/Qwen) or key/value tags (GLM `arg_*`,
/// `param_*`). Returns the prose before the first call and the parsed calls.
/// A `write_file` recovered from a reply that hit the output cap: the
/// path is complete and `content` is the exact prefix that arrived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SalvagedWrite {
    pub path: String,
    pub content: String,
    pub chars: usize,
}

/// Parse one JSON string starting at the opening quote found at or after
/// `from` in `chars`. Returns the decoded text, the index just past the
/// string, and whether the closing quote was present. An unterminated
/// string (the stream was cut) yields the text decoded so far; a trailing
/// incomplete escape sequence is dropped rather than guessed.
fn parse_json_string(chars: &[char], from: usize) -> Option<(String, usize, bool)> {
    let mut i = from;
    while i < chars.len() && chars[i] != '"' {
        i += 1;
    }
    if i >= chars.len() {
        return None;
    }
    i += 1; // opening quote
    let mut out = String::new();
    while i < chars.len() {
        match chars[i] {
            '"' => return Some((out, i + 1, true)),
            '\\' => {
                // An escape cut in half by the stream end keeps the text
                // decoded so far; it is never guessed.
                let Some(esc) = chars.get(i + 1) else {
                    return Some((out, i, false));
                };
                let decoded = match esc {
                    '"' => '"',
                    '\\' => '\\',
                    '/' => '/',
                    'b' => '\u{0008}',
                    'f' => '\u{000C}',
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    'u' => {
                        let Some(hex_chars) = chars.get(i + 2..i + 6) else {
                            return Some((out, i, false));
                        };
                        let hex: String = hex_chars.iter().collect();
                        let Ok(code) = u32::from_str_radix(&hex, 16) else {
                            return Some((out, i, false));
                        };
                        out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                        i += 6;
                        continue;
                    }
                    _ => return Some((out, i, false)),
                };
                out.push(decoded);
                i += 2;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    Some((out, i, false))
}

/// Find `"key"` in a truncated JSON object and parse the string value
/// after its colon.
fn truncated_field(chars: &[char], key: &str, from: usize) -> Option<(String, usize, bool)> {
    let needle: Vec<char> = format!("\"{key}\"").chars().collect();
    let mut i = from;
    while i + needle.len() <= chars.len() {
        if chars[i..i + needle.len()] == needle[..] {
            let mut j = i + needle.len();
            while j < chars.len() && (chars[j] == ':' || chars[j].is_whitespace()) {
                j += 1;
            }
            return parse_json_string(chars, j);
        }
        i += 1;
    }
    None
}

/// Salvage from stream-truncated write_file arguments of the shape
/// `{"path":"...","content":"...` (schema order: path first). The path
/// must be complete; the content may be cut mid-string.
fn salvage_truncated_write(args: &str) -> Option<SalvagedWrite> {
    let chars: Vec<char> = args.chars().collect();
    let (path, next, path_complete) = truncated_field(&chars, "path", 0)?;
    if !path_complete || path.is_empty() {
        return None;
    }
    let (content, _, _) = truncated_field(&chars, "content", next)?;
    if content.is_empty() {
        return None;
    }
    Some(SalvagedWrite {
        chars: content.chars().count(),
        path,
        content,
    })
}

fn textual_tool_calls(content: &str) -> Option<(String, Vec<ToolCall>)> {
    let (head, rest) = content.split_once("<tool_call>")?;
    let mut calls = Vec::new();
    for segment in rest.split("<tool_call>") {
        // An unclosed segment is a call the model abandoned and restarted.
        let Some((body, _)) = segment.split_once("</tool_call>") else {
            continue;
        };
        calls.push(textual_call(body.trim())?);
    }
    if calls.is_empty() || calls.len() > 16 {
        return None;
    }
    let head = head.rsplit("</think>").next().unwrap_or(head);
    Some((head.replace("<think>", "").trim().to_string(), calls))
}

fn textual_call(body: &str) -> Option<ToolCall> {
    let (name, args) = if body.starts_with('{') {
        let v: Value = serde_json::from_str(body).ok()?;
        let args = v.get("arguments").or_else(|| v.get("parameters"))?;
        let args = match args {
            Value::String(s) => serde_json::from_str(s).ok()?,
            other => other.clone(),
        };
        (v.get("name")?.as_str()?.to_string(), args)
    } else {
        let end = body.find('<').unwrap_or(body.len());
        let mut args = serde_json::Map::new();
        let mut rest = &body[end..];
        while let Some(i) = rest.find("_key>") {
            let tag = &rest[rest[..i].rfind('<')? + 1..i];
            let (key, after) = rest[i + 5..].split_once(&format!("</{tag}_key>"))?;
            let after = after.trim_start().strip_prefix(&format!("<{tag}_value>"))?;
            let (raw, after) = after.split_once(&format!("</{tag}_value>"))?;
            let raw = raw.trim();
            // GLM encodes non-string values as JSON; anything else is a string.
            let value = serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.into()));
            args.insert(key.trim().into(), value);
            rest = after;
        }
        (body[..end].trim().to_string(), Value::Object(args))
    };
    let valid = !name.is_empty()
        && name.len() <= 128
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c));
    (valid && args.is_object()).then(|| (String::new(), name, args.to_string()))
}

fn merge_tool_calls(calls: &mut Vec<Option<ToolCall>>, delta: &Value) -> Result<(), String> {
    let Some(tool_calls) = delta.get("tool_calls").filter(|v| !v.is_null()) else {
        return Ok(());
    };
    let tool_calls = tool_calls
        .as_array()
        .ok_or("Model tool calls must be an array")?;
    let mut assigned = HashSet::new();
    for (position, call) in tool_calls.iter().enumerate() {
        if !call.is_object() {
            return Err("Model tool call must be an object".into());
        }
        let id = call
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let index = match call.get("index") {
            Some(v) => {
                let index = v
                    .as_u64()
                    .ok_or("Tool call index must be a nonnegative integer")?;
                if index >= 16 {
                    return Err("Model returned too many tool calls (limit 16)".into());
                }
                index as usize
            }
            None => {
                // Unindexed complete calls can arrive in separate events. Match
                // repeated IDs, otherwise append a new ID instead of merging it
                // into the first function. ID-less fragments use their position.
                id.and_then(|id| {
                    calls.iter().enumerate().find_map(|(index, call)| {
                        (!assigned.contains(&index)
                            && call.as_ref().is_some_and(|call| call.0 == id))
                        .then_some(index)
                    })
                })
                .unwrap_or_else(|| {
                    if assigned.contains(&position) {
                        return calls.len();
                    }
                    match (id, calls.get(position).and_then(Option::as_ref)) {
                        (Some(_), Some(existing)) if !existing.0.is_empty() => calls.len(),
                        _ => position,
                    }
                })
            }
        };
        if index >= 16 {
            return Err("Model returned too many tool calls (limit 16)".into());
        }
        if !assigned.insert(index) {
            return Err("Model returned duplicate tool call indexes in one event".into());
        }
        while calls.len() <= index {
            calls.push(None);
        }
        let target = calls[index].get_or_insert_with(Default::default);
        if let Some(id) = id {
            if id.len() > 128 {
                return Err("Tool call ID is too long".into());
            }
            if !target.0.is_empty() && target.0 != id {
                return Err("Model changed the ID of a tool call while streaming".into());
            }
            target.0 = id.into();
        }
        if let Some(name) = call.pointer("/function/name").and_then(Value::as_str) {
            target.1.push_str(name);
        }
        if let Some(args) = call.pointer("/function/arguments") {
            match args {
                Value::String(fragment) => target.2.push_str(fragment),
                Value::Object(_) if target.2.is_empty() => {
                    target.2 = args.to_string();
                }
                Value::Null => {}
                _ => return Err("Model returned invalid tool call arguments".into()),
            }
        }
        if target.1.len() > 128 || target.2.len() > 64 * 1024 {
            return Err("Model tool call exceeds its size limit".into());
        }
    }
    Ok(())
}

/// Supply unique IDs for upstreams that omit or reuse them. Keep the set for
/// the session rather than deriving it from history, which can be compacted.
pub(crate) fn assign_tool_call_ids(
    calls: &mut [ToolCall],
    used: &mut HashSet<String>,
    counter: &mut u64,
) {
    for call in calls {
        if call.0.is_empty() || !used.insert(call.0.clone()) {
            loop {
                *counter = counter.wrapping_add(1);
                let id = format!("termed_call_{counter}");
                if used.insert(id.clone()) {
                    call.0 = id;
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn textual_tool_call_markup_becomes_calls() {
        let mut r = ModelResponse::default();
        r.push(&json!({"choices":[{"delta":{"content":"Listing.\n<tool_call>list_files\n</think><tool_call>list_files<param_key>path</param_key><param_value>.</param_value></tool_call>"},"finish_reason":"stop"}]})).unwrap();
        let (content, calls) = r.finish().unwrap();
        assert_eq!(content, "Listing.");
        assert_eq!(
            calls,
            vec![(
                String::new(),
                "list_files".into(),
                json!({"path":"."}).to_string()
            )]
        );

        let (_, calls) = textual_tool_calls("<tool_call>{\"name\":\"read_file\",\"arguments\":{\"path\":\"a\",\"end_line\":5}}</tool_call>\n<tool_call>search\n<arg_key>pattern</arg_key>\n<arg_value>x</arg_value>\n</tool_call>").unwrap();
        assert_eq!(calls[0].1, "read_file");
        assert_eq!(
            serde_json::from_str::<Value>(&calls[0].2).unwrap(),
            json!({"path":"a","end_line":5})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&calls[1].2).unwrap(),
            json!({"pattern":"x"})
        );
        assert!(textual_tool_calls("<tool_call>rm -rf /</tool_call>").is_none());
        assert!(textual_tool_calls("plain answer").is_none());
    }

    #[test]
    fn complete_calls_and_indexed_fragments_are_kept_separate() {
        let mut calls = Vec::new();
        merge_tool_calls(
            &mut calls,
            &json!({"tool_calls":[
                {"id":"a","function":{"name":"read_file","arguments":{"path":"a"}}},
                {"id":"b","function":{"name":"search","arguments":"{\"pattern\":\"b\"}"}}
            ]}),
        )
        .unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].as_ref().unwrap().1, "read_file");
        assert_eq!(
            serde_json::from_str::<Value>(&calls[0].as_ref().unwrap().2).unwrap(),
            json!({"path":"a"})
        );
        assert_eq!(calls[1].as_ref().unwrap().1, "search");

        let mut fragments = Vec::new();
        merge_tool_calls(&mut fragments, &json!({"tool_calls":[{"index":0,"id":"c","function":{"name":"read_","arguments":"{\"pa"}}]})).unwrap();
        merge_tool_calls(&mut fragments, &json!({"tool_calls":[{"index":0,"function":{"name":"file","arguments":"th\":\"a\"}"}}]})).unwrap();
        assert_eq!(fragments[0].as_ref().unwrap().1, "read_file");
        assert_eq!(
            serde_json::from_str::<Value>(&fragments[0].as_ref().unwrap().2).unwrap(),
            json!({"path":"a"})
        );
        assert!(
            merge_tool_calls(
                &mut fragments,
                &json!({"tool_calls":[{"index":1_000_000_000}]})
            )
            .is_err()
        );
        assert!(merge_tool_calls(&mut fragments, &json!({"tool_calls":[{"index":-1}]})).is_err());
        assert!(
            merge_tool_calls(
                &mut fragments,
                &json!({"tool_calls":[{"index":0,"id":"different"}]})
            )
            .is_err()
        );
        assert!(
            merge_tool_calls(
                &mut fragments,
                &json!({"tool_calls":[{"index":0,"function":{"arguments":[]}}]})
            )
            .is_err()
        );
    }

    #[test]
    fn unindexed_calls_in_separate_events_do_not_merge() {
        let mut calls = Vec::new();
        merge_tool_calls(&mut calls, &json!({"tool_calls":[{"id":"first","function":{"name":"read_file","arguments":"{}"}}]})).unwrap();
        merge_tool_calls(
            &mut calls,
            &json!({"tool_calls":[{"id":"second","function":{"name":"search","arguments":"{}"}}]}),
        )
        .unwrap();
        assert_eq!(
            calls
                .iter()
                .map(|c| c.as_ref().unwrap().1.as_str())
                .collect::<Vec<_>>(),
            vec!["read_file", "search"]
        );

        // Reused IDs in one event still represent separate calls.
        let mut calls = Vec::new();
        merge_tool_calls(
            &mut calls,
            &json!({"tool_calls":[
                {"id":"same","function":{"name":"read_file","arguments":"{}"}},
                {"id":"same","function":{"name":"search","arguments":"{}"}}
            ]}),
        )
        .unwrap();
        let mut calls: Vec<_> = calls.into_iter().flatten().collect();
        let mut used = HashSet::new();
        let mut counter = 0;
        assign_tool_call_ids(&mut calls, &mut used, &mut counter);
        assert_eq!(calls[0].1, "read_file");
        assert_eq!(calls[1].1, "search");
        assert_ne!(calls[0].0, calls[1].0);

        let mut calls = Vec::new();
        assert!(
            merge_tool_calls(
                &mut calls,
                &json!({"tool_calls":[
                    {"index":0}, {"index":0}
                ]})
            )
            .is_err()
        );
    }

    #[test]
    fn generated_and_reused_tool_ids_stay_unique_across_rounds() {
        let mut used = HashSet::from(["termed_call_1".to_owned(), "reused".to_owned()]);
        let mut calls = vec![
            (String::new(), "read_file".into(), "{}".into()),
            ("reused".into(), "search".into(), "{}".into()),
            ("fresh".into(), "search".into(), "{}".into()),
        ];
        let mut counter = 0;
        assign_tool_call_ids(&mut calls, &mut used, &mut counter);
        assert_eq!(calls[0].0, "termed_call_2");
        assert_eq!(calls[1].0, "termed_call_3");
        assert_eq!(calls[2].0, "fresh");

        // IDs remain reserved even after the corresponding history is compacted.
        let mut later = vec![("fresh".into(), "search".into(), "{}".into())];
        assign_tool_call_ids(&mut later, &mut used, &mut counter);
        assert_eq!(later[0].0, "termed_call_4");
    }

    #[test]
    fn length_stop_salvages_a_partial_write_file() {
        // Streamed write_file, cut mid-content: push still errors (the
        // step must not proceed as if the call completed), but the
        // partial write is recoverable.
        let mut response = ModelResponse::default();
        response
            .push(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"write_file","arguments":"{\"path\":\"docs/a.md\",\"con"}}]}}]}))
            .unwrap();
        response
            .push(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"tent\":\"Hello\\nwor"}}]}}]}))
            .unwrap();
        let err = response
            .push(&json!({"choices":[{"finish_reason":"length"}]}))
            .unwrap_err();
        assert_eq!(err.status, 413);
        let salvaged = response.salvage_write().expect("partial write salvages");
        assert_eq!(salvaged.path, "docs/a.md");
        assert_eq!(salvaged.content, "Hello\nwor");
        assert_eq!(salvaged.chars, 9);

        // A trailing escape cut in half keeps the decoded prefix.
        let mut response = ModelResponse::default();
        response
            .push(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"write_file","arguments":"{\"path\":\"a.txt\",\"content\":\"line\\"}}]}}]}))
            .unwrap();
        assert!(
            response
                .push(&json!({"choices":[{"finish_reason":"length"}]}))
                .is_err()
        );
        let salvaged = response.salvage_write().expect("prefix before cut escape");
        assert_eq!(salvaged.content, "line");

        // Whole-arguments providers: complete JSON in one message that
        // still finished on length.
        let mut response = ModelResponse::default();
        assert!(response
            .push(&json!({"choices":[{"message":{"tool_calls":[{"function":{"name":"write_file","arguments":"{\"path\":\"a.txt\",\"content\":\"whole\"}"}}]},"finish_reason":"length"}]}))
            .is_err());
        let salvaged = response.salvage_write().expect("whole-args write salvages");
        assert_eq!(salvaged.content, "whole");

        // Not salvageable: a different first call, and a cut path.
        let mut response = ModelResponse::default();
        response
            .push(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"read_file","arguments":"{\"path\":\"a.txt\"}"}}]}}]}))
            .unwrap();
        assert!(
            response
                .push(&json!({"choices":[{"finish_reason":"length"}]}))
                .is_err()
        );
        assert!(response.salvage_write().is_none());

        let mut response = ModelResponse::default();
        response
            .push(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"write_file","arguments":"{\"path\":\"docs/a"}}]}}]}))
            .unwrap();
        assert!(
            response
                .push(&json!({"choices":[{"finish_reason":"length"}]}))
                .is_err()
        );
        assert!(response.salvage_write().is_none());
    }

    #[test]
    fn accepts_complete_json_and_finish_events_without_a_delta() {
        let mut response = ModelResponse::default();
        let update = response.push(&json!({"choices":[{"message":{"content":null,"tool_calls":[{"function":{"name":"read_file","arguments":{"path":"notes.txt"}}}]},"finish_reason":"tool_calls"}],"usage":{"total_tokens":12}})).unwrap();
        assert_eq!(update.used, Some(12));
        let (_, calls) = response.finish().unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&calls[0].2).unwrap(),
            json!({"path":"notes.txt"})
        );

        let mut response = ModelResponse::default();
        response
            .push(&json!({"choices":[{"delta":{"content":"hello"}}]}))
            .unwrap();
        response
            .push(&json!({"choices":[{"finish_reason":"stop"}]}))
            .unwrap();
        assert_eq!(response.finish().unwrap().0, "hello");
    }

    #[test]
    fn refuses_incomplete_or_truncated_calls_before_execution() {
        let mut response = ModelResponse::default();
        response.push(&json!({"choices":[{"delta":{"tool_calls":[{"id":"x","function":{"arguments":"{}"}}]}}]})).unwrap();
        assert!(response.finish().is_err());

        let mut response = ModelResponse::default();
        response.push(&json!({"choices":[{"delta":{"content":"looks fine","tool_calls":[{"id":"x","function":{"arguments":"{}"}}]}}]})).unwrap();
        response.done();
        assert!(
            response
                .finish()
                .unwrap_err()
                .message
                .contains("without a function name")
        );

        let mut response = ModelResponse::default();
        response
            .push(
                &json!({"choices":[{"delta":{"content":"looks fine","tool_calls":[{"index":1}]}}]}),
            )
            .unwrap();
        response.done();
        assert!(response.finish().is_err());

        let mut response = ModelResponse::default();
        let error = response
            .push(&json!({"choices":[{"finish_reason":"length"}]}))
            .unwrap_err();
        assert_eq!(error.status, 413);
    }

    #[test]
    fn local_inference_can_finish_on_its_output_budget() {
        // Providers must fail loudly on `length`, but a slow on-device model
        // that simply ran out of room keeps its partial answer.
        let mut response = ModelResponse::default();
        response.allow_truncation(true);
        response
            .push(&json!({"choices":[{"delta":{"content":"partial answer"}}]}))
            .unwrap();
        response
            .push(&json!({"choices":[{"finish_reason":"length"}]}))
            .unwrap();
        assert!(response.was_truncated());
        assert_eq!(response.finish().unwrap().0, "partial answer");

        // A truncated tool call is still refused: it must never execute.
        let mut response = ModelResponse::default();
        response.allow_truncation(true);
        response
            .push(&json!({"choices":[{"delta":{"tool_calls":[{"id":"x","function":{"name":"read_file","arguments":"{"}}]}}]}))
            .unwrap();
        assert_eq!(
            response
                .push(&json!({"choices":[{"finish_reason":"length"}]}))
                .unwrap_err()
                .status,
            413
        );

        // Content filtering stays an error even for local inference.
        let mut response = ModelResponse::default();
        response.allow_truncation(true);
        assert_eq!(
            response
                .push(&json!({"choices":[{"finish_reason":"content_filter"}]}))
                .unwrap_err()
                .status,
            413
        );
    }
}
