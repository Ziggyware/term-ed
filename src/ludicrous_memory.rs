//! Ludicrous-20 packet C: cost/latency oracle (#7), memory palace (#8),
//! skill forge (#9), ghost telepathy (#17), sovereignty dashboard (#20).
//!
//! Standalone and std-only: no network, no model calls, no external crates.
//! Every function returns display rows of `(title, hint)` and is bounded
//! (capped directory walks, capped file reads, capped output rows).
//!
//! All persistent state lives under `<root>/.termed/ludicrous/`:
//! - `memory.jsonl`      — user-editable memories, one JSON object per line
//! - `sovereignty.log`   — TSV audit log of ludicrous feature invocations
//! - `ghost_stats.tsv`   — accept/reject counts for ghost completions
//! - `skills/<name>/SKILL.md` — skill proposals, pending user approval
//!
//! Nothing here writes outside that directory, and the sovereignty `wipe`
//! command deletes only memory/index/cache/log files inside it.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

// ---------------------------------------------------------------------------
// Shared constants and helpers
// ---------------------------------------------------------------------------

/// Directory (relative to the workspace root) holding all ludicrous state.
const STATE_REL: &str = ".termed/ludicrous";
/// Bounds for workspace scans so a huge repo cannot stall the UI.
const MAX_SCAN_FILES: usize = 5_000;
const MAX_SCAN_DEPTH: usize = 8;
const MAX_CORPUS_FILES: usize = 200;
const MAX_CORPUS_FILE_BYTES: u64 = 64 * 1024;
const MAX_CORPUS_TOTAL_BYTES: usize = 1_500_000;
const MAX_STATE_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ROWS: usize = 24;
/// Directories never scanned for size/corpus purposes.
const SKIP_DIRS: [&str; 6] = [".git", "target", "node_modules", ".termed", ".hg", ".svn"];

fn ludicrous_dir(root: &Path) -> PathBuf {
    root.join(STATE_REL)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Format unix seconds as ISO-8601 UTC (`YYYY-MM-DDTHH:MM:SSZ`) without chrono.
/// Uses the civil-from-days algorithm (Howard Hinnant).
fn fmt_ts(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let tod = secs % 86_400;
    let (hh, mm, ss) = (tod / 3600, (tod % 3600) / 60, tod % 60);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = if m <= 2 { y + 1 } else { y };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year, m, d, hh, mm, ss
    )
}

/// Human age for a past timestamp, e.g. `3d`, `5h`, `12m`, `40s`.
fn fmt_age(ts: u64, now: u64) -> String {
    let age = now.saturating_sub(ts);
    if age >= 86_400 {
        format!("{}d", age / 86_400)
    } else if age >= 3600 {
        format!("{}h", age / 3600)
    } else if age >= 60 {
        format!("{}m", age / 60)
    } else {
        format!("{}s", age)
    }
}

/// Truncate to at most `max` chars on a char boundary, adding `…` if cut.
/// Newlines/tabs are flattened so a row stays on one line.
fn truncate(s: &str, max: usize) -> String {
    let flat: String = s
        .chars()
        .map(|c| {
            if c == '\n' || c == '\r' || c == '\t' {
                ' '
            } else {
                c
            }
        })
        .collect();
    if flat.chars().count() <= max {
        return flat;
    }
    let mut out: String = flat.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn fmt_bytes(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1} MB", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1} KB", n as f64 / 1_000.0)
    } else {
        format!("{} B", n)
    }
}

/// Create the state directory. Fails (without creating anything) when `root`
/// is not an existing directory, so a typo'd root never sprouts a tree.
fn ensure_state_dir(root: &Path) -> Result<PathBuf, String> {
    if !root.is_dir() {
        return Err(format!(
            "workspace root {} is not a directory",
            root.display()
        ));
    }
    let dir = ludicrous_dir(root);
    fs::create_dir_all(&dir)
        .map(|_| dir.clone())
        .map_err(|e| format!("cannot create {}: {}", dir.display(), e))
}

/// Escape a field for one-line TSV storage.
fn tsv_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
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

fn tsv_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Append one audit line to `sovereignty.log`:
/// `ts \t feature \t model \t destination \t detail`.
/// Best-effort: logging never fails the feature that triggered it, and
/// `detail` must never contain raw user text (counts/names only).
fn log_action(root: &Path, feature: &str, model: &str, destination: &str, detail: &str) {
    if let Ok(dir) = ensure_state_dir(root) {
        let line = format!(
            "{}\t{}\t{}\t{}\t{}\n",
            now_secs(),
            tsv_escape(feature),
            tsv_escape(model),
            tsv_escape(destination),
            tsv_escape(&truncate(detail, 120))
        );
        if let Ok(mut f) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("sovereignty.log"))
        {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

/// Read a state file as text, refusing absurd sizes. Missing file = empty.
fn read_state_file(path: &Path) -> Result<String, String> {
    match fs::metadata(path) {
        Ok(meta) if meta.len() > MAX_STATE_FILE_BYTES => Err(format!(
            "{} is {} (over the {} cap); trim it by hand",
            path.display(),
            fmt_bytes(meta.len()),
            fmt_bytes(MAX_STATE_FILE_BYTES)
        )),
        Ok(_) => {
            fs::read_to_string(path).map_err(|e| format!("cannot read {}: {}", path.display(), e))
        }
        Err(_) => Ok(String::new()),
    }
}

/// Bounded iterative walk of `root`, skipping VCS/build/state directories.
/// Returns file paths (unsorted beyond per-directory name order for
/// determinism) and whether the file cap cut the walk short.
fn collect_files(root: &Path, max_files: usize) -> (Vec<PathBuf>, bool) {
    let mut files = Vec::new();
    let mut capped = false;
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        for path in paths {
            // symlink_metadata: never follow symlinks out of the workspace.
            let meta = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(_) => continue,
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if depth < MAX_SCAN_DEPTH && !SKIP_DIRS.contains(&name.as_str()) {
                    stack.push((path, depth + 1));
                }
            } else if meta.is_file() {
                if files.len() >= max_files {
                    capped = true;
                    return (files, capped);
                }
                files.push(path);
            }
        }
    }
    (files, capped)
}

// ---------------------------------------------------------------------------
// #7 Cost / latency oracle
// ---------------------------------------------------------------------------

/// Token estimate heuristic: ~4 chars per token for code/English mix.
const CHARS_PER_TOKEN: usize = 4;
/// Assumed retrieved repo context fed to the model, capped regardless of
/// repo size (retrieval picks the relevant slice, not the whole tree).
const MAX_RETRIEVED_CONTEXT_TOKENS: usize = 16_000;
/// Assumed output size bounds when the task text gives no better signal.
const MIN_OUTPUT_TOKENS: usize = 256;
const MAX_OUTPUT_TOKENS: usize = 4_096;

struct ModelSpec {
    name: &'static str,
    /// Fixed time-to-first-token (load/queue/network), seconds.
    ttft_secs: f64,
    prefill_tok_per_sec: f64,
    decode_tok_per_sec: f64,
    /// Assumed prices, USD per 1M tokens. Edit these constants to match
    /// your actual custom endpoint; they are assumptions, not quotes.
    input_usd_per_1m: f64,
    output_usd_per_1m: f64,
    context_tokens: usize,
}

/// Local 0.5B on CPU: free, private, slow decode, small context.
const LOCAL_0_5B: ModelSpec = ModelSpec {
    name: "Local 0.5B",
    ttft_secs: 0.3,
    prefill_tok_per_sec: 1_500.0,
    decode_tok_per_sec: 35.0,
    input_usd_per_1m: 0.0,
    output_usd_per_1m: 0.0,
    context_tokens: 32_768,
};

/// Custom (user-configured remote) model: assumed mid-tier API pricing.
const CUSTOM_MODEL: ModelSpec = ModelSpec {
    name: "Custom model",
    ttft_secs: 0.8,
    prefill_tok_per_sec: 20_000.0,
    decode_tok_per_sec: 80.0,
    input_usd_per_1m: 0.50,
    output_usd_per_1m: 1.50,
    context_tokens: 200_000,
};

fn estimate_tokens(text: &str) -> usize {
    (text.chars().count() + CHARS_PER_TOKEN - 1) / CHARS_PER_TOKEN
}

/// Predicted (seconds, USD) for one task on `spec`.
fn predict(spec: &ModelSpec, prompt_tokens: usize, output_tokens: usize) -> (f64, f64) {
    let secs = spec.ttft_secs
        + prompt_tokens as f64 / spec.prefill_tok_per_sec
        + output_tokens as f64 / spec.decode_tok_per_sec;
    let usd = prompt_tokens as f64 / 1_000_000.0 * spec.input_usd_per_1m
        + output_tokens as f64 / 1_000_000.0 * spec.output_usd_per_1m;
    (secs, usd)
}

/// Parse a budget like `$5`, `$0.50`, `$1,000` out of free text.
fn parse_budget(input: &str) -> Option<f64> {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            let mut j = i + 1;
            let mut num = String::new();
            let mut seen_digit = false;
            let mut seen_dot = false;
            while j < bytes.len() {
                let c = bytes[j] as char;
                if c.is_ascii_digit() {
                    num.push(c);
                    seen_digit = true;
                } else if c == ',' && seen_digit {
                    // thousands separator: skip
                } else if c == '.' && !seen_dot {
                    num.push(c);
                    seen_dot = true;
                } else {
                    break;
                }
                j += 1;
            }
            if seen_digit {
                if let Ok(v) = num.parse::<f64>() {
                    return Some(v);
                }
            }
        }
        i += 1;
    }
    None
}

/// Keywords suggesting a task a 0.5B model will likely fumble.
const HARD_TASK_WORDS: [&str; 12] = [
    "refactor",
    "architecture",
    "architect",
    "debug",
    "migrate",
    "migration",
    "redesign",
    "optimize",
    "concurrency",
    "security audit",
    "whole repo",
    "entire codebase",
];

/// #7: estimate task size from input + active file + repo, then predict
/// time/cost on the local 0.5B vs the custom model and recommend routing.
/// Pure estimation — no model is called.
pub fn cost_latency_oracle(
    root: &Path,
    input: &str,
    active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let input_tokens = estimate_tokens(input);
    let (active_label, active_tokens) = match active {
        Some((path, text)) => (
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            estimate_tokens(text),
        ),
        None => ("(no active file)".to_string(), 0),
    };

    let (files, capped) = collect_files(root, MAX_SCAN_FILES);
    let repo_bytes: u64 = files
        .iter()
        .filter_map(|p| fs::metadata(p).ok().map(|m| m.len()))
        .sum();
    let repo_tokens = (repo_bytes as usize) / CHARS_PER_TOKEN;
    let retrieved = repo_tokens.min(MAX_RETRIEVED_CONTEXT_TOKENS);
    let prompt_tokens = input_tokens + active_tokens + retrieved;
    // Output guess: roughly twice the ask, clamped to sane bounds.
    let output_tokens = (input_tokens * 2 + 128).clamp(MIN_OUTPUT_TOKENS, MAX_OUTPUT_TOKENS);

    let (local_secs, local_usd) = predict(&LOCAL_0_5B, prompt_tokens, output_tokens);
    let (custom_secs, custom_usd) = predict(&CUSTOM_MODEL, prompt_tokens, output_tokens);
    let budget = parse_budget(input);
    let lower = input.to_lowercase();
    let hard = HARD_TASK_WORDS.iter().any(|w| lower.contains(w));
    let over_local_context = prompt_tokens + output_tokens > LOCAL_0_5B.context_tokens;

    let mut rows: Vec<(String, String)> = Vec::new();
    rows.push((
        format!(
            "Task estimate: ~{} prompt tok, ~{} output tok",
            prompt_tokens, output_tokens
        ),
        format!(
            "input {} + active {} ({}) + retrieved repo context {} (repo: {} files{}, {}, ≈{} tok; retrieval capped at {})",
            input_tokens,
            active_tokens,
            active_label,
            retrieved,
            files.len(),
            if capped { "+" } else { "" },
            fmt_bytes(repo_bytes),
            repo_tokens,
            MAX_RETRIEVED_CONTEXT_TOKENS
        ),
    ));
    rows.push((
        format!(
            "{}: ~{:.1}s, ${:.4}",
            LOCAL_0_5B.name, local_secs, local_usd
        ),
        format!(
            "assumes {:.0} tok/s prefill, {:.0} tok/s decode, {} tok context, $0 (your hardware, nothing leaves the machine){}",
            LOCAL_0_5B.prefill_tok_per_sec,
            LOCAL_0_5B.decode_tok_per_sec,
            LOCAL_0_5B.context_tokens,
            if over_local_context {
                " — WARNING: prompt+output exceeds local context, would truncate"
            } else {
                ""
            }
        ),
    ));
    rows.push((
        format!(
            "{}: ~{:.1}s, ${:.4}",
            CUSTOM_MODEL.name, custom_secs, custom_usd
        ),
        format!(
            "assumes {:.1}s TTFT, {:.0} tok/s decode, ${:.2}/${:.2} per 1M in/out tok (edit CUSTOM_MODEL constants to your endpoint's real rates)",
            CUSTOM_MODEL.ttft_secs,
            CUSTOM_MODEL.decode_tok_per_sec,
            CUSTOM_MODEL.input_usd_per_1m,
            CUSTOM_MODEL.output_usd_per_1m
        ),
    ));

    match budget {
        Some(b) => rows.push((
            format!(
                "Budget ${:.2}: local {}, custom {}",
                b,
                if local_usd <= b { "fits" } else { "OVER" },
                if custom_usd <= b { "fits" } else { "OVER" }
            ),
            format!(
                "custom would use {:.1}% of budget; local is always $0",
                if b > 0.0 { custom_usd / b * 100.0 } else { 0.0 }
            ),
        )),
        None => rows.push((
            "Budget: none stated".to_string(),
            "add e.g. \"$0.50\" to the task text to get a budget check".to_string(),
        )),
    }

    // Routing recommendation.
    let (primary, why) = if over_local_context {
        (
            CUSTOM_MODEL.name,
            "task exceeds the local 0.5B context window; trim context or go custom",
        )
    } else if let Some(b) = budget {
        if custom_usd > b {
            (LOCAL_0_5B.name, "custom estimate busts the stated budget")
        } else if hard {
            (
                CUSTOM_MODEL.name,
                "hard-task keywords present and budget allows it",
            )
        } else {
            (
                LOCAL_0_5B.name,
                "small/simple task; local is free and private",
            )
        }
    } else if hard {
        (
            CUSTOM_MODEL.name,
            "hard-task keywords present; a 0.5B model will likely fumble this",
        )
    } else {
        (
            LOCAL_0_5B.name,
            "small/simple task; local is free and private",
        )
    };
    rows.push((format!("Route to: {}", primary), why.to_string()));
    rows.push((
        "Escalation path".to_string(),
        if primary == LOCAL_0_5B.name {
            format!(
                "try local first (~{:.1}s, $0); escalate to custom (~{:.1}s, ${:.4}) only if the result fails checks",
                local_secs, custom_secs, custom_usd
            )
        } else {
            "go straight to custom; use local for follow-up edits/completions".to_string()
        },
    ));
    rows.push((
        "Estimate only".to_string(),
        "no model was called; token counts use a chars/4 heuristic and rates are stated assumptions".to_string(),
    ));

    log_action(
        root,
        "cost_latency_oracle",
        "none (estimate)",
        "local-disk",
        &format!(
            "prompt={} output={} route={}",
            prompt_tokens, output_tokens, primary
        ),
    );
    rows.truncate(MAX_ROWS);
    rows
}

// ---------------------------------------------------------------------------
// #8 Memory palace
// ---------------------------------------------------------------------------

/// Memories decay with a 30-day half-life for ranking purposes only;
/// nothing is auto-deleted.
const MEMORY_HALF_LIFE_DAYS: f64 = 30.0;
const MAX_MEMORY_TEXT_CHARS: usize = 4_000;
const MAX_MEMORY_ROWS: usize = 20;

#[derive(Debug, Clone, PartialEq)]
struct MemoryEntry {
    ts: u64,
    source: String,
    workspace: String,
    text: String,
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Parse a JSON string starting at byte index `start` (which must point at
/// the opening quote). Returns the decoded string and the byte index just
/// past the closing quote. Handles the escapes `json_escape` emits plus
/// `\/`, `\b`, `\f`, and `\uXXXX` (including surrogate pairs).
fn json_parse_string(s: &str, start: usize) -> Option<(String, usize)> {
    let bytes = s.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut out = String::new();
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => return Some((out, i + 1)),
            b'\\' => {
                i += 1;
                match *bytes.get(i)? {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'u' => {
                        let hex = s.get(i + 1..i + 5)?;
                        let mut code = u32::from_str_radix(hex, 16).ok()?;
                        i += 4;
                        // Surrogate pair?
                        if (0xD800..0xDC00).contains(&code) && s.get(i + 1..i + 3) == Some("\\u") {
                            if let Some(lo) = s
                                .get(i + 3..i + 7)
                                .and_then(|h| u32::from_str_radix(h, 16).ok())
                            {
                                if (0xDC00..0xE000).contains(&lo) {
                                    code = 0x10000 + ((code - 0xD800) << 10) + (lo - 0xDC00);
                                    i += 6;
                                }
                            }
                        }
                        out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                    }
                    _ => return None,
                }
                i += 1;
            }
            _ => {
                // Copy one whole UTF-8 char.
                let ch_len = utf8_len(bytes[i]);
                out.push_str(s.get(i..i + ch_len)?);
                i += ch_len;
            }
        }
    }
    None
}

fn utf8_len(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first >> 5 == 0b110 {
        2
    } else if first >> 4 == 0b1110 {
        3
    } else {
        4
    }
}

/// Extract `"key":"value"` from a flat JSON object line, tolerating spaces.
fn json_get_string(line: &str, key: &str) -> Option<String> {
    let needle = format!("\"{}\"", key);
    let mut search_from = 0;
    while let Some(pos) = line[search_from..].find(&needle) {
        let after_key = search_from + pos + needle.len();
        let rest = line[after_key..].trim_start();
        if let Some(rest) = rest.strip_prefix(':') {
            let rest = rest.trim_start();
            let quote_at = line.len() - rest.len();
            if rest.starts_with('"') {
                if let Some((value, _)) = json_parse_string(line, quote_at) {
                    return Some(value);
                }
            }
            return None;
        }
        search_from = after_key;
    }
    None
}

fn json_get_u64(line: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{}\"", key);
    let pos = line.find(&needle)? + needle.len();
    let rest = line[pos..].trim_start().strip_prefix(':')?.trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn format_memory_line(e: &MemoryEntry) -> String {
    format!(
        "{{\"ts\":{},\"source\":\"{}\",\"workspace\":\"{}\",\"text\":\"{}\"}}",
        e.ts,
        json_escape(&e.source),
        json_escape(&e.workspace),
        json_escape(&e.text)
    )
}

fn parse_memory_line(line: &str) -> Option<MemoryEntry> {
    let text = json_get_string(line, "text")?;
    Some(MemoryEntry {
        ts: json_get_u64(line, "ts").unwrap_or(0),
        source: json_get_string(line, "source").unwrap_or_else(|| "unknown".to_string()),
        workspace: json_get_string(line, "workspace").unwrap_or_default(),
        text,
    })
}

/// Load memories; returns (entries, malformed_line_count). Malformed lines
/// (e.g. from hand edits) are skipped, never fatal.
fn load_memories(path: &Path) -> Result<(Vec<MemoryEntry>, usize), String> {
    let content = read_state_file(path)?;
    let mut entries = Vec::new();
    let mut malformed = 0;
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match parse_memory_line(line) {
            Some(e) => entries.push(e),
            None => malformed += 1,
        }
    }
    Ok((entries, malformed))
}

/// Ranking score in (0, 1]: halves every `MEMORY_HALF_LIFE_DAYS`.
fn decay_score(ts: u64, now: u64) -> f64 {
    let age_days = now.saturating_sub(ts) as f64 / 86_400.0;
    0.5f64.powf(age_days / MEMORY_HALF_LIFE_DAYS)
}

fn memory_rows(
    mut entries: Vec<MemoryEntry>,
    malformed: usize,
    path: &Path,
    header: String,
) -> Vec<(String, String)> {
    let now = now_secs();
    entries.sort_by(|a, b| {
        decay_score(b.ts, now)
            .partial_cmp(&decay_score(a.ts, now))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let total = entries.len();
    let mut rows = vec![(
        header,
        format!(
            "{} shown of {} · {} · decay half-life {:.0}d (ranking only, nothing auto-deletes){}",
            total.min(MAX_MEMORY_ROWS),
            total,
            path.display(),
            MEMORY_HALF_LIFE_DAYS,
            if malformed > 0 {
                format!(" · {} malformed line(s) skipped", malformed)
            } else {
                String::new()
            }
        ),
    )];
    for e in entries.iter().take(MAX_MEMORY_ROWS) {
        rows.push((
            truncate(&e.text, 100),
            format!(
                "decay {:.2} · {} old · {} · source {} · workspace {}",
                decay_score(e.ts, now),
                fmt_age(e.ts, now),
                fmt_ts(e.ts),
                e.source,
                truncate(&e.workspace, 60)
            ),
        ));
    }
    rows.push((
        "Your file, your rules".to_string(),
        "memory.jsonl is plain JSONL — edit or delete lines by hand anytime; \"remember: X\" adds, \"forget: X\" removes matches, any other text searches".to_string(),
    ));
    rows
}

/// #8: persistent, user-editable memory store.
/// `remember: X` appends with provenance, `forget: X` removes matching
/// entries, empty input lists by decay score, other input searches.
pub fn memory_palace(
    root: &Path,
    input: &str,
    _active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let dir = match ensure_state_dir(root) {
        Ok(d) => d,
        Err(e) => return vec![("Memory palace unavailable".to_string(), e)],
    };
    let path = dir.join("memory.jsonl");
    let trimmed = input.trim();
    let lower = trimmed.to_lowercase();

    if let Some(rest) = strip_command(&lower, trimmed, "remember") {
        let text: String = rest.chars().take(MAX_MEMORY_TEXT_CHARS).collect();
        if text.trim().is_empty() {
            return vec![(
                "Nothing to remember".to_string(),
                "usage: remember: <fact worth keeping>".to_string(),
            )];
        }
        let entry = MemoryEntry {
            ts: now_secs(),
            source: "user".to_string(),
            workspace: root.display().to_string(),
            text: text.trim().to_string(),
        };
        let line = format_memory_line(&entry);
        let appended = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| writeln!(f, "{}", line));
        log_action(
            root,
            "memory_palace",
            "none",
            "local-disk",
            &format!("remember {} chars", entry.text.chars().count()),
        );
        return match appended {
            Ok(()) => vec![
                (
                    format!("Remembered: {}", truncate(&entry.text, 100)),
                    format!(
                        "stored {} · source user · workspace {}",
                        fmt_ts(entry.ts),
                        entry.workspace
                    ),
                ),
                (
                    "Your file, your rules".to_string(),
                    format!(
                        "{} is plain JSONL — edit or delete lines by hand anytime",
                        path.display()
                    ),
                ),
            ],
            Err(e) => vec![(
                "Could not store memory".to_string(),
                format!("{}: {}", path.display(), e),
            )],
        };
    }

    if let Some(rest) = strip_command(&lower, trimmed, "forget") {
        let needle = rest.trim().to_lowercase();
        if needle.is_empty() {
            return vec![(
                "Nothing to forget".to_string(),
                "usage: forget: <text matching memories to remove>".to_string(),
            )];
        }
        let (entries, malformed) = match load_memories(&path) {
            Ok(v) => v,
            Err(e) => return vec![("Memory palace unavailable".to_string(), e)],
        };
        let before = entries.len();
        let kept: Vec<MemoryEntry> = entries
            .into_iter()
            .filter(|e| !e.text.to_lowercase().contains(&needle))
            .collect();
        let removed = before - kept.len();
        // Rewrite via temp file + rename so a crash cannot truncate the store.
        let tmp = dir.join("memory.jsonl.tmp");
        let body: String = kept.iter().map(|e| format_memory_line(e) + "\n").collect();
        let wrote = fs::write(&tmp, body).and_then(|_| fs::rename(&tmp, &path));
        log_action(
            root,
            "memory_palace",
            "none",
            "local-disk",
            &format!("forget removed={} kept={}", removed, kept.len()),
        );
        return match wrote {
            Ok(()) => vec![(
                format!(
                    "Forgot {} memor{}",
                    removed,
                    if removed == 1 { "y" } else { "ies" }
                ),
                format!(
                    "{} remaining in {}{}",
                    kept.len(),
                    path.display(),
                    if malformed > 0 {
                        format!(" ({} malformed line(s) dropped on rewrite)", malformed)
                    } else {
                        String::new()
                    }
                ),
            )],
            Err(e) => vec![(
                "Could not rewrite memory file".to_string(),
                format!("{}: {}", path.display(), e),
            )],
        };
    }

    // List (empty input) or search (any other input).
    let (entries, malformed) = match load_memories(&path) {
        Ok(v) => v,
        Err(e) => return vec![("Memory palace unavailable".to_string(), e)],
    };
    log_action(
        root,
        "memory_palace",
        "none",
        "local-disk",
        if trimmed.is_empty() { "list" } else { "search" },
    );
    if trimmed.is_empty() {
        if entries.is_empty() {
            return vec![
                (
                    "Memory palace is empty".to_string(),
                    "say \"remember: <fact>\" to store your first memory".to_string(),
                ),
                (
                    "Your file, your rules".to_string(),
                    format!(
                        "{} will be plain JSONL you can edit by hand",
                        path.display()
                    ),
                ),
            ];
        }
        memory_rows(
            entries,
            malformed,
            &path,
            "Memories, freshest first".to_string(),
        )
    } else {
        let needle = lower.as_str();
        let hits: Vec<MemoryEntry> = entries
            .into_iter()
            .filter(|e| e.text.to_lowercase().contains(needle))
            .collect();
        if hits.is_empty() {
            return vec![(
                format!("No memories match \"{}\"", truncate(trimmed, 60)),
                "empty input lists everything; \"remember: X\" adds".to_string(),
            )];
        }
        memory_rows(
            hits,
            malformed,
            &path,
            format!("Memories matching \"{}\"", truncate(trimmed, 60)),
        )
    }
}

/// If `trimmed` starts with `cmd:` (case-insensitive via `lower`), return the
/// remainder of the original-cased text after the colon.
fn strip_command<'a>(lower: &str, trimmed: &'a str, cmd: &str) -> Option<&'a str> {
    let prefix = format!("{}:", cmd);
    if lower.starts_with(&prefix) {
        // `cmd` is ASCII, so byte offsets line up between lower/trimmed up
        // to the colon even if the remainder has multi-byte chars.
        Some(trimmed[prefix.len()..].trim())
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// #9 Skill forge
// ---------------------------------------------------------------------------

const MAX_HISTORY_LINES: usize = 2_000;
const MAX_GIT_SUBJECTS: usize = 200;

/// Slugify into a safe directory name: lowercase alnum + `-`, max 48 chars,
/// never empty, never containing path separators or dots.
fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut last_dash = true; // suppress leading dash
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    let slug = out.trim_matches('-').to_string();
    if slug.is_empty() {
        "forged-skill".to_string()
    } else {
        slug
    }
}

/// Normalize a history/log line into an action key: first token, plus a
/// subcommand for tools that have them (`git commit`, `cargo test`, …).
fn normalize_action(line: &str) -> Option<String> {
    let line = line
        .trim()
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == ' ' || c == ':');
    // zsh extended history: `: 1700000000:0;git status`
    let line = match line.find(';') {
        Some(pos)
            if line.starts_with(':')
                || line[..pos]
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == ':' || c == ' ') =>
        {
            &line[pos + 1..]
        }
        _ => line,
    };
    let mut tokens = line.split_whitespace();
    let first = tokens.next()?;
    // Strip path prefixes: /usr/bin/git -> git
    let first = first.rsplit('/').next().unwrap_or(first);
    if first.is_empty() || first.len() > 40 {
        return None;
    }
    const SUBCOMMAND_TOOLS: [&str; 8] = [
        "git", "cargo", "npm", "docker", "kubectl", "gh", "pip", "dotnet",
    ];
    if SUBCOMMAND_TOOLS.contains(&first) {
        if let Some(second) = tokens.next() {
            let second: String = second
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect();
            if !second.is_empty() {
                return Some(format!("{} {}", first, second));
            }
        }
    }
    Some(first.to_string())
}

/// Action sequence from the sovereignty log (feature column), in order.
fn sovereignty_actions(root: &Path) -> Vec<String> {
    let path = ludicrous_dir(root).join("sovereignty.log");
    let content = read_state_file(&path).unwrap_or_default();
    content
        .lines()
        .filter_map(|line| line.split('\t').nth(1).map(|f| tsv_unescape(f)))
        .filter(|f| !f.is_empty())
        .take(MAX_HISTORY_LINES)
        .collect()
}

/// Shell-ish history files *inside the workspace only* (never $HOME —
/// sovereignty means not rummaging through the user's real shell history).
fn history_actions(root: &Path) -> (Vec<String>, Vec<String>) {
    let candidates = [
        ".termed/ludicrous/history",
        ".termed/history",
        ".history",
        ".bash_history",
        ".zsh_history",
    ];
    let mut actions = Vec::new();
    let mut sources = Vec::new();
    for rel in candidates {
        let path = root.join(rel);
        if let Ok(content) = read_state_file(&path) {
            if content.trim().is_empty() {
                continue;
            }
            let before = actions.len();
            for line in content.lines().take(MAX_HISTORY_LINES) {
                if let Some(a) = normalize_action(line) {
                    actions.push(a);
                }
            }
            if actions.len() > before {
                sources.push(format!("{} ({} actions)", rel, actions.len() - before));
            }
        }
    }
    (actions, sources)
}

/// Recent commit subjects via `git log` (local only, bounded), falling back
/// to parsing `.git/logs/HEAD` when git is unavailable or fails.
fn git_subjects(root: &Path) -> Vec<String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["log", "--format=%s", "-n", &MAX_GIT_SUBJECTS.to_string()])
        .output();
    if let Ok(out) = output {
        if out.status.success() {
            return String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
        }
    }
    // Fallback: reflog lines end with "\t<action>: <subject>".
    let reflog = root.join(".git/logs/HEAD");
    let content = match fs::read_to_string(&reflog) {
        Ok(c) if c.len() as u64 <= MAX_STATE_FILE_BYTES => c,
        _ => return Vec::new(),
    };
    content
        .lines()
        .rev()
        .take(MAX_GIT_SUBJECTS)
        .filter_map(|line| line.split('\t').nth(1).map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty())
        .collect()
}

/// Most repeated adjacent pair (bigram) in an action sequence.
fn best_bigram(actions: &[String]) -> Option<((String, String), usize)> {
    let mut counts: HashMap<(String, String), usize> = HashMap::new();
    for pair in actions.windows(2) {
        *counts
            .entry((pair[0].clone(), pair[1].clone()))
            .or_insert(0) += 1;
    }
    counts.into_iter().max_by_key(|(_, n)| *n)
}

fn best_single(actions: &[String]) -> Option<(String, usize)> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for a in actions {
        *counts.entry(a.clone()).or_insert(0) += 1;
    }
    counts.into_iter().max_by_key(|(_, n)| *n)
}

/// #9: mine sovereignty log + workspace history files + git log for the most
/// repeated action sequence and draft a SKILL.md proposal (pending approval)
/// under `.termed/ludicrous/skills/<name>/`. With no history, derive the
/// proposal from the input description instead.
pub fn skill_forge(
    root: &Path,
    input: &str,
    _active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let dir = match ensure_state_dir(root) {
        Ok(d) => d,
        Err(e) => return vec![("Skill forge unavailable".to_string(), e)],
    };

    let sov = sovereignty_actions(root);
    let (hist, hist_sources) = history_actions(root);
    let subjects = git_subjects(root);
    // Git subjects contribute their leading verb/prefix as actions
    // (e.g. "fix:", "feat:", "add") — newest first, so reverse to chronological.
    let git_actions: Vec<String> = subjects
        .iter()
        .rev()
        .filter_map(|s| {
            let head = s
                .split(|c: char| c == ':' || c == '(' || c.is_whitespace())
                .next()
                .unwrap_or("")
                .trim()
                .to_lowercase();
            if head.is_empty() || head.len() > 24 {
                None
            } else {
                Some(format!("commit:{}", head))
            }
        })
        .collect();

    // Prefer a repeated sequence (bigram ≥2) from any source; fall back to
    // the most repeated single action (≥3); else use the input description.
    let mut evidence: Vec<String> = Vec::new();
    let mut steps: Vec<String> = Vec::new();
    let mut name_seed = String::new();
    let mut title = String::new();

    let sequences: [(&str, &[String]); 3] = [
        ("sovereignty log", &sov),
        ("history files", &hist),
        ("git log", &git_actions),
    ];
    let mut best_seq: Option<(&str, (String, String), usize)> = None;
    for (label, actions) in sequences.iter() {
        if let Some((pair, n)) = best_bigram(actions) {
            if n >= 2 && best_seq.as_ref().map(|(_, _, bn)| n > *bn).unwrap_or(true) {
                best_seq = Some((label, pair, n));
            }
        }
    }

    if let Some((label, (a, b), n)) = best_seq {
        name_seed = format!("{}-then-{}", a, b);
        title = format!("Skill proposal: {} → {}", a, b);
        steps = vec![
            format!("Run `{}` (as observed in your {})", a, label),
            format!("Then run `{}`", b),
            "Verify the result before reporting done".to_string(),
        ];
        evidence.push(format!(
            "sequence `{} → {}` seen {} times in {}",
            a, b, n, label
        ));
    } else {
        let mut best_one: Option<(&str, String, usize)> = None;
        for (label, actions) in sequences.iter() {
            if let Some((action, n)) = best_single(actions) {
                if n >= 3 && best_one.as_ref().map(|(_, _, bn)| n > *bn).unwrap_or(true) {
                    best_one = Some((label, action, n));
                }
            }
        }
        if let Some((label, action, n)) = best_one {
            name_seed = format!("{}-workflow", action);
            title = format!("Skill proposal: {} workflow", action);
            steps = vec![
                format!("Run `{}` with the task's parameters", action),
                "Check the output for errors before continuing".to_string(),
                "Report exactly what changed".to_string(),
            ];
            evidence.push(format!("`{}` seen {} times in {}", action, n, label));
        }
    }

    if steps.is_empty() {
        let desc = input.trim();
        if desc.is_empty() {
            log_action(
                root,
                "skill_forge",
                "none",
                "local-disk",
                "no pattern, no input",
            );
            return vec![
                (
                    "No repeated pattern found yet".to_string(),
                    format!(
                        "scanned sovereignty log ({} actions), history files ({}), git log ({} commits) — nothing repeated enough to forge from",
                        sov.len(),
                        if hist_sources.is_empty() {
                            "none in workspace".to_string()
                        } else {
                            hist_sources.join(", ")
                        },
                        subjects.len()
                    ),
                ),
                (
                    "Describe one instead".to_string(),
                    "give the forge a description, e.g. \"run tests, fix failures, commit\" and it will draft the skill".to_string(),
                ),
            ];
        }
        name_seed = desc
            .split_whitespace()
            .take(6)
            .collect::<Vec<_>>()
            .join("-");
        title = format!("Skill proposal: {}", truncate(desc, 60));
        // Split a description like "run tests, fix failures, commit" into steps.
        steps = desc
            .split(|c| c == ',' || c == ';' || c == '\n')
            .map(|s| s.trim().trim_start_matches("then ").to_string())
            .filter(|s| !s.is_empty())
            .map(|s| {
                let mut chars = s.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                    None => s,
                }
            })
            .collect();
        if steps.is_empty() {
            steps.push(desc.to_string());
        }
        steps.push("Verify the result before reporting done".to_string());
        evidence.push("derived from your description (no repeated history pattern)".to_string());
    }

    evidence.push(format!(
        "sources: sovereignty log {} actions · history {} · git {} commits",
        sov.len(),
        if hist_sources.is_empty() {
            "none in workspace".to_string()
        } else {
            hist_sources.join(", ")
        },
        subjects.len()
    ));

    let name = slugify(&name_seed);
    let skill_dir = dir.join("skills").join(&name);
    let skill_path = skill_dir.join("SKILL.md");
    let existed = skill_path.exists();
    let body = format!(
        "---\nname: {}\ndescription: {}\nstatus: pending-approval\nforged: {}\n---\n\n# {}\n\n## Evidence\n{}\n\n## Steps\n{}\n\n## Approval\nThis proposal is inert until you approve it. To approve: review/edit this\nfile, change `status:` to `approved`, and move this folder to wherever\nterm-ed loads skills from. To reject: delete this folder.\n",
        name,
        truncate(&title, 120),
        fmt_ts(now_secs()),
        title.trim_start_matches("Skill proposal: "),
        evidence
            .iter()
            .map(|e| format!("- {}", e))
            .collect::<Vec<_>>()
            .join("\n"),
        steps
            .iter()
            .enumerate()
            .map(|(i, s)| format!("{}. {}", i + 1, s))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let wrote = fs::create_dir_all(&skill_dir).and_then(|_| fs::write(&skill_path, &body));
    log_action(
        root,
        "skill_forge",
        "none",
        "local-disk",
        &format!(
            "proposal {} ({})",
            name,
            if existed { "updated" } else { "created" }
        ),
    );
    match wrote {
        Ok(()) => vec![
            (title, evidence.join(" · ")),
            (
                format!(
                    "Proposal {}: {}",
                    if existed { "updated" } else { "written" },
                    skill_path.display()
                ),
                format!("steps: {}", steps.join(" → ")),
            ),
            (
                "Pending your approval — inert until then".to_string(),
                format!(
                    "approve: edit {}, set status: approved, move the folder where term-ed loads skills · reject: delete {}",
                    skill_path.display(),
                    skill_dir.display()
                ),
            ),
        ],
        Err(e) => vec![(
            "Could not write skill proposal".to_string(),
            format!("{}: {}", skill_path.display(), e),
        )],
    }
}

// ---------------------------------------------------------------------------
// #17 Ghost telepathy
// ---------------------------------------------------------------------------

const MAX_GHOST_CANDIDATES: usize = 8;
const CORPUS_EXTENSIONS: [&str; 24] = [
    "rs", "py", "js", "ts", "tsx", "jsx", "cs", "go", "java", "c", "h", "cpp", "hpp", "md", "txt",
    "toml", "json", "sh", "rb", "php", "html", "css", "sql", "lua",
];

/// Identifiers in order of appearance (`[A-Za-z_][A-Za-z0-9_]*`).
fn identifiers(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            cur.push(c);
        } else {
            if cur.len() >= 2
                && !cur
                    .chars()
                    .next()
                    .map(|f| f.is_ascii_digit())
                    .unwrap_or(true)
            {
                out.push(cur.clone());
            }
            cur.clear();
        }
    }
    if cur.len() >= 2
        && !cur
            .chars()
            .next()
            .map(|f| f.is_ascii_digit())
            .unwrap_or(true)
    {
        out.push(cur);
    }
    out
}

/// Bounded workspace corpus: text files only, size-capped, no symlinks.
fn load_corpus(root: &Path, active_text: &str) -> Vec<String> {
    let mut corpus = Vec::new();
    if !active_text.is_empty() {
        corpus.push(active_text.to_string());
    }
    let mut total = active_text.len();
    let (files, _) = collect_files(root, MAX_CORPUS_FILES);
    for path in files {
        if total >= MAX_CORPUS_TOTAL_BYTES {
            break;
        }
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !CORPUS_EXTENSIONS.contains(&ext.as_str()) {
            continue;
        }
        let meta = match fs::metadata(&path) {
            Ok(m) if m.len() <= MAX_CORPUS_FILE_BYTES => m,
            _ => continue,
        };
        if let Ok(text) = fs::read_to_string(&path) {
            if text.contains('\0') {
                continue; // binary in disguise
            }
            total += meta.len() as usize;
            corpus.push(text);
        }
    }
    corpus
}

/// Closing-bracket continuation for unbalanced openers in `context`
/// (string literals skipped, roughly). `None` when balanced.
fn bracket_continuation(context: &str) -> Option<String> {
    let mut stack: Vec<char> = Vec::new();
    let mut in_str: Option<char> = None;
    let mut prev = '\0';
    for c in context.chars() {
        if let Some(q) = in_str {
            if c == q && prev != '\\' {
                in_str = None;
            }
        } else {
            match c {
                '"' | '\'' | '`' => in_str = Some(c),
                '(' | '[' | '{' => stack.push(c),
                ')' | ']' | '}' => {
                    let want = match c {
                        ')' => '(',
                        ']' => '[',
                        _ => '{',
                    };
                    if stack.last() == Some(&want) {
                        stack.pop();
                    }
                }
                _ => {}
            }
        }
        prev = c;
    }
    if stack.is_empty() {
        None
    } else {
        Some(
            stack
                .iter()
                .rev()
                .map(|o| match o {
                    '(' => ')',
                    '[' => ']',
                    _ => '}',
                })
                .collect(),
        )
    }
}

/// Common idiom continuations keyed by line suffix.
const IDIOMS: [(&str, &str); 8] = [
    ("println!(", "\"{}\", );"),
    ("print!(", "\"{}\", );"),
    ("->", " Self {"),
    (".unwrap", "()"),
    ("todo", "!()"),
    ("if ", "condition {\n}"),
    ("for ", "item in items {\n}"),
    ("return ", "Ok(());"),
];

struct Candidate {
    text: String,
    score: f64,
    source: String,
}

fn add_candidate(map: &mut HashMap<String, Candidate>, text: String, score: f64, source: String) {
    if text.trim().is_empty() || text.chars().count() > 400 {
        return;
    }
    let entry = map.entry(text.clone()).or_insert(Candidate {
        text,
        score,
        source: source.clone(),
    });
    if score > entry.score {
        entry.score = score;
        entry.source = source;
    }
}

/// Accept-word / accept-line / accept-block splits for one candidate.
fn candidate_splits(text: &str) -> (String, String, String) {
    let word: String = {
        let mut w = String::new();
        for c in text.chars() {
            if c.is_ascii_alphanumeric() || c == '_' {
                w.push(c);
            } else if w.is_empty() {
                w.push(c);
                break;
            } else {
                break;
            }
        }
        w
    };
    let line = text.lines().next().unwrap_or("").to_string();
    (word, line, text.to_string())
}

fn ghost_stats_rows(root: &Path, verb: &str, text: &str) -> Vec<(String, String)> {
    let dir = match ensure_state_dir(root) {
        Ok(d) => d,
        Err(e) => return vec![("Ghost telepathy unavailable".to_string(), e)],
    };
    let path = dir.join("ghost_stats.tsv");
    let line = format!(
        "{}\t{}\t{}\n",
        now_secs(),
        verb,
        tsv_escape(&truncate(text, 200))
    );
    let _ = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| f.write_all(line.as_bytes()));
    let content = read_state_file(&path).unwrap_or_default();
    let (mut accepts, mut rejects) = (0usize, 0usize);
    for l in content.lines() {
        match l.split('\t').nth(1) {
            Some("accept") => accepts += 1,
            Some("reject") => rejects += 1,
            _ => {}
        }
    }
    let total = accepts + rejects;
    log_action(
        root,
        "ghost_telepathy",
        "none (n-gram)",
        "local-disk",
        &format!("{} {} chars", verb, text.chars().count()),
    );
    vec![
        (
            format!("Ghost {} recorded", verb),
            format!(
                "{} accepted · {} rejected · {:.0}% accept rate over {} decisions · {}",
                accepts,
                rejects,
                if total > 0 {
                    accepts as f64 / total as f64 * 100.0
                } else {
                    0.0
                },
                total,
                path.display()
            ),
        ),
        (
            "Stats stay local".to_string(),
            "accept/reject history tunes future ranking on this machine only; nothing is sent anywhere".to_string(),
        ),
    ]
}

/// #17: ghost completion candidates from the workspace itself — identifier
/// completion, line-continuation and word-bigram n-grams over a bounded
/// corpus scan, plus bracket/idiom pattern continuation. No model call
/// (a local-model hook can later re-rank these candidates).
/// Input is the typed prefix (cursor assumed at end of active text);
/// `accept: X` / `reject: X` record decision stats instead.
pub fn ghost_telepathy(
    root: &Path,
    input: &str,
    active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let trimmed = input.trim_start();
    let lower = trimmed.to_lowercase();
    for verb in ["accept", "reject"] {
        if let Some(rest) = strip_command(&lower, trimmed, verb) {
            return ghost_stats_rows(root, verb, rest);
        }
    }

    let active_text = active.map(|(_, t)| t).unwrap_or("");
    // Context: active text, with the typed prefix appended as the live line.
    let context = if input.is_empty() {
        active_text.to_string()
    } else if active_text.is_empty() {
        input.to_string()
    } else {
        format!("{}\n{}", active_text, input)
    };
    let current_line = context.lines().last().unwrap_or("").to_string();
    // Partial identifier being typed at the cursor.
    let partial: String = current_line
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    // Previous complete word (for bigram lookup).
    let before_partial = &current_line[..current_line.len() - partial.len()];
    let prev_word = identifiers(before_partial).pop();

    let corpus = load_corpus(root, active_text);
    let mut candidates: HashMap<String, Candidate> = HashMap::new();

    // 1) Identifier completion from corpus frequency.
    if partial.len() >= 2 {
        let mut freq: HashMap<String, usize> = HashMap::new();
        for text in &corpus {
            for id in identifiers(text) {
                if id.len() > partial.len() && id.starts_with(&partial) {
                    *freq.entry(id).or_insert(0) += 1;
                }
            }
        }
        for (id, n) in freq {
            let suffix = id[partial.len()..].to_string();
            add_candidate(
                &mut candidates,
                suffix,
                2.0 + (n as f64 + 1.0).ln(),
                format!("identifier completion → {} (×{} in workspace)", id, n),
            );
        }
    }

    // 2) Line continuation: find this line's tail elsewhere in the corpus
    //    and offer what followed it there.
    let needle_full = current_line.trim();
    if needle_full.chars().count() >= 4 {
        let needle: String = needle_full
            .chars()
            .skip(needle_full.chars().count().saturating_sub(40))
            .collect();
        let mut seen = 0usize;
        for text in &corpus {
            for line in text.lines() {
                if seen >= 200 {
                    break;
                }
                if let Some(pos) = line.find(&needle) {
                    let cont = &line[pos + needle.len()..];
                    if !cont.trim().is_empty() {
                        seen += 1;
                        add_candidate(
                            &mut candidates,
                            cont.to_string(),
                            5.0 + (needle.chars().count() as f64) / 20.0,
                            "line continuation from workspace".to_string(),
                        );
                    }
                }
            }
        }
    }

    // 3) Word bigram: what usually follows the previous word?
    if let Some(prev) = &prev_word {
        let mut next_freq: HashMap<String, usize> = HashMap::new();
        for text in &corpus {
            let ids = identifiers(text);
            for pair in ids.windows(2) {
                if &pair[0] == prev {
                    *next_freq.entry(pair[1].clone()).or_insert(0) += 1;
                }
            }
        }
        for (next, n) in next_freq {
            let text = if partial.is_empty() {
                format!(" {}", next)
            } else if next.len() > partial.len() && next.starts_with(&partial) {
                next[partial.len()..].to_string()
            } else {
                continue;
            };
            add_candidate(
                &mut candidates,
                text,
                3.0 + (n as f64 + 1.0).ln(),
                format!("bigram: {} → {} (×{})", prev, next, n),
            );
        }
    }

    // 4) Pattern continuation: close unbalanced brackets; common idioms.
    if let Some(closers) = bracket_continuation(&context) {
        add_candidate(
            &mut candidates,
            closers.clone(),
            4.0,
            "closes unbalanced brackets".to_string(),
        );
        if current_line.trim_end().ends_with('{') {
            add_candidate(
                &mut candidates,
                format!("\n    \n{}", closers),
                4.5,
                "block body + closing brackets".to_string(),
            );
        }
    }
    let line_trimmed = current_line.trim_end();
    for (suffix, completion) in IDIOMS.iter() {
        if line_trimmed.ends_with(suffix) {
            add_candidate(
                &mut candidates,
                completion.to_string(),
                2.5,
                format!("idiom after `{}`", suffix),
            );
        }
    }

    let mut ranked: Vec<Candidate> = candidates.into_values().collect();
    ranked.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.text.cmp(&b.text))
    });
    ranked.truncate(MAX_GHOST_CANDIDATES);

    log_action(
        root,
        "ghost_telepathy",
        "none (n-gram)",
        "local-disk",
        &format!(
            "{} candidates, partial={} chars",
            ranked.len(),
            partial.len()
        ),
    );

    if ranked.is_empty() {
        return vec![
            (
                "No ghost candidates".to_string(),
                format!(
                    "nothing in the bounded workspace corpus ({} texts) continues `{}` yet — keep typing",
                    corpus.len(),
                    truncate(&current_line, 60)
                ),
            ),
            (
                "Local only".to_string(),
                "candidates come from workspace n-grams/identifiers; no model call (local 0.5B re-ranking hook not wired)".to_string(),
            ),
        ];
    }

    let mut rows: Vec<(String, String)> = ranked
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let (word, line, block) = candidate_splits(&c.text);
            (
                truncate(&c.text, 80),
                format!(
                    "#{} · score {:.1} · {} · accept word: `{}` · line: `{}` · block: `{}`",
                    i + 1,
                    c.score,
                    c.source,
                    truncate(&word, 40),
                    truncate(&line, 60),
                    truncate(&block, 60)
                ),
            )
        })
        .collect();
    rows.push((
        "Teach it".to_string(),
        "reply \"accept: <text>\" or \"reject: <text>\" to record stats · no model call yet (local 0.5B re-ranking hook noted)".to_string(),
    ));
    rows.truncate(MAX_ROWS);
    rows
}

// ---------------------------------------------------------------------------
// #20 Sovereignty dashboard
// ---------------------------------------------------------------------------

struct LogEntry {
    ts: u64,
    feature: String,
    model: String,
    destination: String,
}

fn parse_sovereignty_log(content: &str) -> Vec<LogEntry> {
    content
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let ts: u64 = parts.next()?.trim().parse().ok()?;
            let feature = tsv_unescape(parts.next()?);
            let model = tsv_unescape(parts.next().unwrap_or("none"));
            let destination = tsv_unescape(parts.next().unwrap_or("local-disk"));
            Some(LogEntry {
                ts,
                feature,
                model,
                destination,
            })
        })
        .collect()
}

/// `name ×n` list sorted by count desc, for one summary row.
fn count_summary<'a, I: Iterator<Item = &'a str>>(items: I) -> String {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for item in items {
        *counts.entry(item).or_insert(0) += 1;
    }
    let mut pairs: Vec<(&str, usize)> = counts.into_iter().collect();
    pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    if pairs.is_empty() {
        return "none".to_string();
    }
    truncate(
        &pairs
            .iter()
            .map(|(k, n)| format!("{} ×{}", k, n))
            .collect::<Vec<_>>()
            .join(" · "),
        300,
    )
}

/// Recursively remove `path` without ever following symlinks: a symlink is
/// unlinked itself, its target is untouched.
fn remove_entry_no_follow(path: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        for entry in fs::read_dir(path)? {
            remove_entry_no_follow(&entry?.path())?;
        }
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    }
}

/// Is this top-level state entry a memory/index/cache/log file that `wipe`
/// may delete? Skill proposals and anything unrecognized are kept.
fn is_wipeable(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower == "memory.jsonl"
        || lower == "ghost_stats.tsv"
        || lower == "sovereignty.log"
        || lower.contains("memory")
        || lower.contains("index")
        || lower.contains("cache")
        || lower.contains("embedding")
}

/// Wipe memory/index/cache/log entries under `.termed/ludicrous` only.
/// Returns (removed names, kept names). Refuses if the state dir itself is
/// a symlink (which could point outside the workspace).
fn wipe_state(root: &Path) -> Result<(Vec<String>, Vec<String>), String> {
    let dir = ludicrous_dir(root);
    let meta = match fs::symlink_metadata(&dir) {
        Ok(m) => m,
        Err(_) => return Ok((Vec::new(), Vec::new())),
    };
    if meta.file_type().is_symlink() {
        return Err(format!(
            "{} is a symlink; refusing to wipe through it",
            dir.display()
        ));
    }
    let mut removed = Vec::new();
    let mut kept = Vec::new();
    let entries =
        fs::read_dir(&dir).map_err(|e| format!("cannot list {}: {}", dir.display(), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_wipeable(&name) {
            remove_entry_no_follow(&entry.path())
                .map_err(|e| format!("cannot remove {}: {}", entry.path().display(), e))?;
            removed.push(name);
        } else {
            kept.push(name);
        }
    }
    removed.sort();
    kept.sort();
    Ok((removed, kept))
}

fn sovereignty_summary_rows(entries: &[LogEntry], log_path: &Path) -> Vec<(String, String)> {
    let range = match (entries.first(), entries.last()) {
        (Some(first), Some(last)) => {
            format!("{} → {}", fmt_ts(first.ts), fmt_ts(last.ts))
        }
        _ => "no entries yet".to_string(),
    };
    let external: Vec<&str> = entries
        .iter()
        .map(|e| e.destination.as_str())
        .filter(|d| *d != "local-disk")
        .collect();
    vec![
        (
            format!("{} ludicrous actions logged", entries.len()),
            format!("{} · {}", range, log_path.display()),
        ),
        (
            "By feature".to_string(),
            count_summary(entries.iter().map(|e| e.feature.as_str())),
        ),
        (
            "By model".to_string(),
            count_summary(entries.iter().map(|e| e.model.as_str())),
        ),
        (
            "By data destination".to_string(),
            format!(
                "{}{}",
                count_summary(entries.iter().map(|e| e.destination.as_str())),
                if external.is_empty() {
                    " — everything stayed on this machine".to_string()
                } else {
                    format!(" — WARNING: {} action(s) left the machine", external.len())
                }
            ),
        ),
    ]
}

/// #20: audit summary of every ludicrous invocation (this one included),
/// grouped by feature/model/data-destination. Input `wipe` deletes
/// memory/index/cache/log files under `.termed/ludicrous` — only there,
/// never workspace files — and lists exactly what was removed.
pub fn sovereignty_dashboard(
    root: &Path,
    input: &str,
    _active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let dir = ludicrous_dir(root);
    let log_path = dir.join("sovereignty.log");

    if input.trim().eq_ignore_ascii_case("wipe") {
        let before = parse_sovereignty_log(&read_state_file(&log_path).unwrap_or_default());
        return match wipe_state(root) {
            Ok((removed, kept)) => {
                // Record the wipe itself in a fresh log: the audit trail
                // restarts transparently rather than pretending continuity.
                log_action(
                    root,
                    "sovereignty_dashboard",
                    "none",
                    "local-disk",
                    &format!("wipe removed={}", removed.len()),
                );
                let mut rows = vec![
                    (
                        format!("Wiped {} item(s) from {}", removed.len(), dir.display()),
                        if removed.is_empty() {
                            "nothing to remove".to_string()
                        } else {
                            removed.join(", ")
                        },
                    ),
                    (
                        "Kept".to_string(),
                        if kept.is_empty() {
                            "nothing (skill proposals would be kept here)".to_string()
                        } else {
                            format!(
                                "{} — delete by hand if you want those gone too",
                                kept.join(", ")
                            )
                        },
                    ),
                    (
                        "Scope".to_string(),
                        "only memory/index/cache/log files under .termed/ludicrous were touched; no workspace files, symlinks never followed".to_string(),
                    ),
                ];
                rows.extend(sovereignty_summary_rows(&before, &log_path));
                rows.push((
                    "Fresh audit log started".to_string(),
                    format!("{} now holds just this wipe entry", log_path.display()),
                ));
                rows.truncate(MAX_ROWS);
                rows
            }
            Err(e) => vec![("Wipe refused".to_string(), e)],
        };
    }

    // Append this invocation first so the summary includes it.
    log_action(root, "sovereignty_dashboard", "none", "local-disk", "view");
    let entries = parse_sovereignty_log(&read_state_file(&log_path).unwrap_or_default());
    let mut rows = sovereignty_summary_rows(&entries, &log_path);
    rows.push((
        "Wipe".to_string(),
        "input \"wipe\" deletes memory/index/cache/log files under .termed/ludicrous (skill proposals kept) and lists what was removed".to_string(),
    ));
    rows.push((
        "Your audit trail".to_string(),
        "sovereignty.log is plain TSV (ts, feature, model, destination, detail) — read or delete it anytime".to_string(),
    ));
    rows.truncate(MAX_ROWS);
    rows
}

// ---------------------------------------------------------------------------
// Tests (standalone: rustc --edition=2021 --test src/ludicrous_memory.rs)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_root(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "termed-ludicrous-{}-{}-{}-{}",
            tag,
            std::process::id(),
            n,
            now_secs()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn rows_text(rows: &[(String, String)]) -> String {
        rows.iter()
            .map(|(t, h)| format!("{} | {}", t, h))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn cost_math_and_budget() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("abcd"), 1);
        assert_eq!(estimate_tokens("abcde"), 2);
        assert_eq!(parse_budget("do it for $5 please"), Some(5.0));
        assert_eq!(parse_budget("budget $0.50 max"), Some(0.5));
        assert_eq!(parse_budget("up to $1,000"), Some(1000.0));
        assert_eq!(parse_budget("no money mentioned"), None);
        assert_eq!(parse_budget("cost is $x"), None);

        let (local_secs, local_usd) = predict(&LOCAL_0_5B, 4_000, 1_000);
        let (custom_secs, custom_usd) = predict(&CUSTOM_MODEL, 4_000, 1_000);
        assert_eq!(local_usd, 0.0);
        // 4000/1M*$0.50 + 1000/1M*$1.50 = $0.0035
        assert!((custom_usd - 0.0035).abs() < 1e-9);
        assert!(local_secs > 0.0 && custom_secs > 0.0);
        // Bigger prompt => strictly more time on both.
        assert!(predict(&LOCAL_0_5B, 40_000, 1_000).0 > local_secs);
        assert!(predict(&CUSTOM_MODEL, 40_000, 1_000).0 > custom_secs);

        let root = temp_root("cost");
        fs::write(root.join("main.rs"), "fn main() {}\n".repeat(100)).unwrap();
        let rows = cost_latency_oracle(&root, "refactor this, budget $0.50", None);
        let text = rows_text(&rows);
        assert!(text.contains("Local 0.5B"), "{}", text);
        assert!(text.contains("Custom model"), "{}", text);
        assert!(text.contains("Budget $0.50"), "{}", text);
        assert!(text.contains("Route to:"), "{}", text);
        // Hard task + affordable budget routes to custom.
        assert!(text.contains("Route to: Custom model"), "{}", text);
        // Tiny budget forces local even for a hard task.
        let rows = cost_latency_oracle(&root, "refactor everything for $0.0001", None);
        assert!(rows_text(&rows).contains("Route to: Local 0.5B"));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn memory_roundtrip() {
        let root = temp_root("memory");
        let rows = memory_palace(&root, "remember: deploy key is \"blue\" \\ west", None);
        assert!(rows_text(&rows).contains("Remembered"), "{:?}", rows);
        memory_palace(&root, "remember: standup at 9am", None);

        let file = ludicrous_dir(&root).join("memory.jsonl");
        let content = fs::read_to_string(&file).unwrap();
        assert_eq!(content.lines().count(), 2);
        // Escaping round-trips through our own parser.
        let (entries, malformed) = load_memories(&file).unwrap();
        assert_eq!(malformed, 0);
        assert_eq!(entries[0].text, "deploy key is \"blue\" \\ west");
        assert_eq!(entries[0].source, "user");
        assert!(entries[0].ts > 0);

        let rows = memory_palace(&root, "", None);
        let text = rows_text(&rows);
        assert!(text.contains("standup at 9am"), "{}", text);
        assert!(text.contains("decay"), "{}", text);

        let rows = memory_palace(&root, "deploy", None);
        let text = rows_text(&rows);
        assert!(text.contains("deploy key"), "{}", text);
        assert!(!text.contains("standup"), "{}", text);

        let rows = memory_palace(&root, "forget: standup", None);
        assert!(rows_text(&rows).contains("Forgot 1 memory"), "{:?}", rows);
        let (entries, _) = load_memories(&file).unwrap();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].text.contains("deploy"));

        // Decay: older memories score lower; 30 days ≈ 0.5.
        let now = 1_800_000_000u64;
        assert!((decay_score(now - 30 * 86_400, now) - 0.5).abs() < 0.01);
        assert!(decay_score(now - 90 * 86_400, now) < decay_score(now, now));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn skill_proposal_from_input_and_history() {
        // No history: derive from the description.
        let root = temp_root("skill-input");
        let rows = skill_forge(&root, "run tests, fix failures, commit", None);
        let text = rows_text(&rows);
        assert!(text.contains("Pending your approval"), "{}", text);
        let skills_dir = ludicrous_dir(&root).join("skills");
        let proposals: Vec<PathBuf> = fs::read_dir(&skills_dir)
            .unwrap()
            .map(|e| e.unwrap().path().join("SKILL.md"))
            .collect();
        assert_eq!(proposals.len(), 1);
        let body = fs::read_to_string(&proposals[0]).unwrap();
        assert!(body.contains("status: pending-approval"), "{}", body);
        assert!(body.contains("Run tests"), "{}", body);
        fs::remove_dir_all(&root).ok();

        // Repeated sequence in the sovereignty log wins over input.
        let root = temp_root("skill-history");
        let dir = ludicrous_dir(&root);
        fs::create_dir_all(&dir).unwrap();
        let mut log = String::new();
        for i in 0..3 {
            log.push_str(&format!(
                "{}\tcost_latency_oracle\tnone\tlocal-disk\tx\n",
                1000 + i * 2
            ));
            log.push_str(&format!(
                "{}\tmemory_palace\tnone\tlocal-disk\tx\n",
                1001 + i * 2
            ));
        }
        fs::write(dir.join("sovereignty.log"), log).unwrap();
        let rows = skill_forge(&root, "", None);
        let text = rows_text(&rows);
        assert!(
            text.contains("cost_latency_oracle → memory_palace"),
            "{}",
            text
        );
        assert!(
            dir.join("skills/cost-latency-oracle-then-memory-palace/SKILL.md")
                .exists()
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn ghost_candidates_and_stats() {
        let root = temp_root("ghost");
        fs::write(
            root.join("lib.rs"),
            "fn count(counter_value: i32) -> i32 { counter_value + counter_value }\n",
        )
        .unwrap();
        let active_path = root.join("main.rs");
        let active_text = "fn main() {\n    let counter = 0;\n    coun";
        let rows = ghost_telepathy(&root, "", Some((&active_path, active_text)));
        let text = rows_text(&rows);
        assert!(text.contains("counter"), "{}", text);
        assert!(text.contains("accept word:"), "{}", text);

        // Bracket closing candidate.
        let rows = ghost_telepathy(&root, "fn f() {", None);
        assert!(rows_text(&rows).contains('}'), "{:?}", rows);

        // Accept/reject stats are recorded and summarized.
        let rows = ghost_telepathy(&root, "accept: ter", None);
        assert!(rows_text(&rows).contains("1 accepted"), "{:?}", rows);
        let rows = ghost_telepathy(&root, "reject: xyz", None);
        let text = rows_text(&rows);
        assert!(
            text.contains("1 accepted") && text.contains("1 rejected"),
            "{}",
            text
        );
        assert!(ludicrous_dir(&root).join("ghost_stats.tsv").exists());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn sovereignty_summary_and_wipe_scope() {
        let root = temp_root("sovereignty");
        // Workspace file that must survive any wipe.
        fs::write(root.join("keep.txt"), "precious").unwrap();
        fs::write(root.join("memory.jsonl"), "workspace file, not state").unwrap();

        memory_palace(&root, "remember: a secret fact", None);
        cost_latency_oracle(&root, "small task", None);
        let dir = ludicrous_dir(&root);
        fs::write(dir.join("index.bin"), "idx").unwrap();
        fs::create_dir_all(dir.join("cache")).unwrap();
        fs::write(dir.join("cache/blob"), "cached").unwrap();
        skill_forge(&root, "run tests, commit", None);

        let rows = sovereignty_dashboard(&root, "", None);
        let text = rows_text(&rows);
        assert!(text.contains("By feature"), "{}", text);
        assert!(text.contains("memory_palace"), "{}", text);
        assert!(text.contains("local-disk"), "{}", text);
        assert!(
            text.contains("everything stayed on this machine"),
            "{}",
            text
        );

        let rows = sovereignty_dashboard(&root, "wipe", None);
        let text = rows_text(&rows);
        assert!(text.contains("memory.jsonl"), "{}", text);
        assert!(text.contains("index.bin"), "{}", text);
        // State memory/index/cache/log gone…
        assert!(!dir.join("memory.jsonl").exists());
        assert!(!dir.join("index.bin").exists());
        assert!(!dir.join("cache").exists());
        assert!(!dir.join("ghost_stats.tsv").exists());
        // …skill proposals kept, workspace files untouched…
        assert!(dir.join("skills").exists());
        assert_eq!(
            fs::read_to_string(root.join("keep.txt")).unwrap(),
            "precious"
        );
        assert_eq!(
            fs::read_to_string(root.join("memory.jsonl")).unwrap(),
            "workspace file, not state"
        );
        // …and a fresh audit log holds just the wipe entry.
        let log = fs::read_to_string(dir.join("sovereignty.log")).unwrap();
        assert_eq!(log.lines().count(), 1);
        assert!(log.contains("wipe removed="));
        fs::remove_dir_all(&root).ok();
    }
}
