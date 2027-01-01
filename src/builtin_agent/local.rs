use super::*;

/// Interpret the local server's live generation state (from
/// `/healthz`) as a one-line diagnosis. This is the measured answer
/// to "why is there no first token yet": the server reports which
/// phase it is in, how many prompt tokens it accepted, how many it
/// has generated, and whether the output is being withheld inside a
/// `<think>` block. Frozen generated-token counts across watchdog
/// probes mean a wedged decode; rising counts in `in_think` mean
/// the model is reasoning privately; `prefill` means the prompt is
/// still being processed (slow on CPU for long contexts).
pub(super) fn describe_generation(health: &Value) -> String {
    let status = health
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let Some(generation) = health.get("generation").filter(|g| !g.is_null()) else {
        return format!("server health: status={status}, no generation active");
    };
    let phase = generation
        .get("phase")
        .and_then(Value::as_str)
        .unwrap_or("?");
    let prompt_tokens = generation
        .get("prompt_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let generated = generation
        .get("generated_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let elapsed = generation
        .get("elapsed_s")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let in_think = generation
        .get("in_think")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if phase == "prefill" {
        format!(
            "server is still prefilling the prompt ({prompt_tokens} tokens, \
             {elapsed:.0}s elapsed, no token yet) — long contexts process \
             slowly on CPU"
        )
    } else if in_think {
        format!(
            "server is generating inside a <think> block ({generated} tokens \
             so far in {elapsed:.0}s) — that text is withheld until the \
             model finishes thinking"
        )
    } else {
        format!(
            "server is generating ({generated} tokens in {elapsed:.0}s, \
             prompt {prompt_tokens} tokens)"
        )
    }
}

/// Probe the local server's `/healthz` with a short timeout and
/// format its live diagnosis plus the server log tail. Used by the
/// first-token watchdog and stall errors so a silent stream becomes
/// a measurement instead of a guess. Local endpoint only.
pub(super) fn format_local_diagnostics(endpoint: &str) -> String {
    let http = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(3)))
        .build()
        .new_agent();
    let tail = crate::local_server::log_tail_excerpt();
    let tail_suffix = if tail.is_empty() {
        String::new()
    } else {
        format!(" Log tail: {tail}")
    };
    match crate::local_server::probe(&http, endpoint) {
        Some(info) => format!("Diagnostics: {}.{tail_suffix}", describe_generation(&info)),
        None => format!(
            "Diagnostics: local server did not answer a health probe at \
             {endpoint}.{tail_suffix}"
        ),
    }
}

/// Whether an error text is a local model-load failure (the model could not
/// be fetched or loaded) rather than a generic provider outage. Local
/// failures come from the on-device server, whose message naming the cause
/// is more useful to the user than a generic "install dependencies" line.
pub(super) fn local_load_failure(msg: &str) -> bool {
    let m = msg.to_ascii_lowercase();
    m.contains("failed to load")
        || m.contains("could not list files")
        || m.contains("could not download")
        || m.contains("no .onnx")
        || m.contains("no tokenizer.json")
        || m.contains("not reachable")
}

/// Whether a step failure is the output-cap length stop: the response
/// assembler reports it as status 413 with this message when a reply ends
/// with finish_reason "length" and tool calls attached (the calls are
/// discarded). A provider's own HTTP 413 (request too large) carries a
/// different message, so both halves are required.
pub(super) fn length_stop_failure(msg: &str, status: Option<u16>) -> bool {
    status == Some(413) && msg.contains("stopped with length")
}

/// Per-turn cap on partial-write salvages (see ModelResponse::salvage_write):
/// generous enough for a multi-chunk file built across several capped
/// replies, small enough that a model which keeps overrunning still
/// terminates via the ordinary length-stop failure.
pub(super) const MAX_SALVAGES_PER_TURN: u32 = 4;

/// The bounded length-stop recovery decision: after a length stop, the
/// step may be retried once with this instruction appended to the history;
/// a second length stop (or any other failure) gets no recovery. Returns
/// the nudge text when a retry should happen.
pub(super) fn length_recovery_nudge(
    retries_used: u32,
    msg: &str,
    status: Option<u16>,
) -> Option<&'static str> {
    if retries_used >= 1 || !length_stop_failure(msg, status) {
        return None;
    }
    Some(
        "Your previous reply was cut off at the output limit and its tool calls were \
         discarded — nothing from it ran. Re-issue the work in smaller pieces: at most \
         ~6,000 characters of file content per tool call (write_file for the first \
         chunk, then append_file for each next chunk), one file per reply if needed, \
         and keep any summary brief. Do not repeat work that already succeeded.",
    )
}
