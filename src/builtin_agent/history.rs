use super::*;

/// History byte budget derived from the configured model limits:
/// the configured context length (≈4 bytes/token, generous for
/// code) caps the ceiling, and the output reserve is subtracted so
/// prompt+reply fits the model's window. Floored so a tiny
/// configured window still leaves a usable conversation.
pub(super) fn history_budget(options: &AgentConfig) -> usize {
    let mut budget = 320 * 1024usize;
    if options.onnx.context_length > 0 {
        let by_context = options.onnx.context_length.saturating_mul(4);
        budget = budget.min(by_context.max(48 * 1024));
    }
    if options.max_output_tokens > 0 {
        let reserve = options.max_output_tokens.saturating_mul(4);
        budget = budget.saturating_sub(reserve).max(48 * 1024);
    }
    budget
}

pub(super) fn compact_history(history: &mut Vec<Value>, system_bytes: usize, options: &AgentConfig) {
    // Role-aware compaction protects the current goal and the latest
    // assistant/tool exchange, and removes older exchanges as complete units.
    *history = crate::ai::compact_messages(history, history_budget(options), system_bytes);
}

/// Best-effort salvage of malformed tool-call arguments from small
/// local models: unwrap a one-object array, strip code fences, and
/// drop trailing commas. Returns the parsed object only when a
/// repair produces valid JSON — semantics are never invented.
pub(super) fn repair_tool_args(raw: &str) -> Option<Value> {
    fn try_parse(text: &str) -> Option<Value> {
        let v: Value = serde_json::from_str(text).ok()?;
        match v {
            Value::Array(items) if items.len() == 1 => {
                let only = items.into_iter().next()?;
                only.is_object().then_some(only)
            }
            other if other.is_object() => Some(other),
            _ => None,
        }
    }
    let trimmed = raw.trim();
    if let Some(v) = try_parse(trimmed) {
        return Some(v);
    }
    let unfenced = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .map(|r| r.strip_suffix("```").unwrap_or(r).trim())
        .unwrap_or(trimmed);
    if let Some(v) = try_parse(unfenced) {
        return Some(v);
    }
    let chars: Vec<char> = unfenced.chars().collect();
    let mut repaired = String::with_capacity(unfenced.len());
    for (i, c) in chars.iter().enumerate() {
        if *c == ',' {
            let next = chars[i + 1..].iter().find(|ch| !ch.is_whitespace());
            if matches!(next, Some('}') | Some(']')) {
                continue;
            }
        }
        repaired.push(*c);
    }
    try_parse(&repaired)
}
