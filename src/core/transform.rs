//! Parameterized Transform Selection engine (shared core).
//!
//! This module replaces the ~128 one-off trivial commands that used to be
//! registered individually (copy-as-X, wrap/unwrap-in-Y, extract-Z,
//! sort-by-W, toggle-trailing-punctuation, exotic case, encode/decode,
//! align-on-X, …) with a single data-driven catalog plus one dispatcher.
//! Surfaces render ONE "Transform Selection" picker from [`catalog`] and
//! run the chosen entry through [`apply`]; no transform logic lives in
//! either the TUI or the desktop UI, and adding a transform is one catalog
//! row plus one match arm here.
//!
//! Every transform is a pure `&str -> Result<String, String>` function:
//!
//! * [`TransformKind::Replace`] — the result replaces the selection.
//! * [`TransformKind::Copy`] — the result is a formatted rendering of the
//!   selection meant for the clipboard (copy-as-JSON/SQL/shell/…); the
//!   buffer is not modified.
//! * [`TransformKind::Extract`] — the result is the list of matches found
//!   in the selection, one per line, de-duplicated in first-seen order;
//!   meant for the clipboard or a new buffer, never an in-place replace.
//!
//! std-only: base64, URL/hex/binary codecs, HTML/unicode escaping and all
//! extract scanners are hand-rolled here so the core gains no dependency.

use std::collections::HashSet;

/// What a surface should do with a transform's output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TransformKind {
    /// Replace the selection with the result.
    Replace,
    /// Copy the result to the clipboard; leave the buffer untouched.
    Copy,
    /// Extracted matches, one per line; copy or open in a new buffer.
    Extract,
}

/// One catalog entry: everything a picker UI needs to render and dispatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransformInfo {
    /// Stable machine id passed to [`apply`], e.g. `"case-snake"`.
    pub id: &'static str,
    /// Human title for the picker, e.g. `"snake_case"`.
    pub title: &'static str,
    /// Picker group, e.g. `"Case"`, `"Wrap / Unwrap"`, `"Copy As"`.
    pub category: &'static str,
    /// Whether the transform needs a non-empty selection. All current
    /// transforms do; the flag exists so a future whole-buffer transform
    /// can say otherwise without changing the picker.
    pub needs_selection: bool,
    /// How the surface should consume the result.
    pub kind: TransformKind,
}

const fn info(
    id: &'static str,
    title: &'static str,
    category: &'static str,
    kind: TransformKind,
) -> TransformInfo {
    TransformInfo {
        id,
        title,
        category,
        needs_selection: true,
        kind,
    }
}

use TransformKind::{Extract, Replace};

/// The full transform catalog, in picker display order (grouped by
/// category). This table is the single declaration site: ids, titles and
/// categories exist nowhere else.
static CATALOG: &[TransformInfo] = &[
    // -- Case -------------------------------------------------------------
    info("case-upper", "UPPERCASE", "Case", Replace),
    info("case-lower", "lowercase", "Case", Replace),
    info("case-title", "Title Case", "Case", Replace),
    info("case-sentence", "Sentence case", "Case", Replace),
    info("case-constant", "CONSTANT_CASE", "Case", Replace),
    info("case-snake", "snake_case", "Case", Replace),
    info("case-kebab", "kebab-case", "Case", Replace),
    info("case-camel", "camelCase", "Case", Replace),
    info("case-pascal", "PascalCase", "Case", Replace),
    info("case-train", "Train-Case", "Case", Replace),
    info("case-dot", "dot.case", "Case", Replace),
    info("case-path", "path/case", "Case", Replace),
    info("case-alternating", "aLtErNaTiNg CaSe", "Case", Replace),
    info("case-slug", "url-slug", "Case", Replace),
    info("case-swap", "sWAP cASE", "Case", Replace),
    // -- Encode / Decode --------------------------------------------------
    info("encode-base64", "Base64 encode", "Encode / Decode", Replace),
    info("decode-base64", "Base64 decode", "Encode / Decode", Replace),
    info("encode-url", "URL encode", "Encode / Decode", Replace),
    info("decode-url", "URL decode", "Encode / Decode", Replace),
    info("encode-hex", "Hex encode", "Encode / Decode", Replace),
    info("decode-hex", "Hex decode", "Encode / Decode", Replace),
    info("encode-binary", "Binary encode", "Encode / Decode", Replace),
    info("decode-binary", "Binary decode", "Encode / Decode", Replace),
    info("rot13", "ROT13", "Encode / Decode", Replace),
    info("escape-html", "HTML escape", "Encode / Decode", Replace),
    info("unescape-html", "HTML unescape", "Encode / Decode", Replace),
    info(
        "escape-unicode",
        "Unicode escape (\\uXXXX)",
        "Encode / Decode",
        Replace,
    ),
    info(
        "unescape-unicode",
        "Unicode unescape",
        "Encode / Decode",
        Replace,
    ),
    info("escape-regex", "Regex escape", "Encode / Decode", Replace),
    // -- Wrap / Unwrap ----------------------------------------------------
    info(
        "wrap-single-quotes",
        "Wrap in 'single quotes'",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "unwrap-single-quotes",
        "Unwrap 'single quotes'",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "wrap-double-quotes",
        "Wrap in \"double quotes\"",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "unwrap-double-quotes",
        "Unwrap \"double quotes\"",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "wrap-backticks",
        "Wrap in `backticks`",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "unwrap-backticks",
        "Unwrap `backticks`",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "wrap-parens",
        "Wrap in (parentheses)",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "unwrap-parens",
        "Unwrap (parentheses)",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "wrap-brackets",
        "Wrap in [brackets]",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "unwrap-brackets",
        "Unwrap [brackets]",
        "Wrap / Unwrap",
        Replace,
    ),
    info("wrap-braces", "Wrap in {braces}", "Wrap / Unwrap", Replace),
    info("unwrap-braces", "Unwrap {braces}", "Wrap / Unwrap", Replace),
    info(
        "wrap-angle",
        "Wrap in <angle brackets>",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "unwrap-angle",
        "Unwrap <angle brackets>",
        "Wrap / Unwrap",
        Replace,
    ),
    info("wrap-bold", "Wrap in **bold**", "Wrap / Unwrap", Replace),
    info("unwrap-bold", "Unwrap **bold**", "Wrap / Unwrap", Replace),
    info("wrap-italic", "Wrap in *italic*", "Wrap / Unwrap", Replace),
    info("unwrap-italic", "Unwrap *italic*", "Wrap / Unwrap", Replace),
    info(
        "wrap-strike",
        "Wrap in ~~strikethrough~~",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "unwrap-strike",
        "Unwrap ~~strikethrough~~",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "wrap-wikilink",
        "Wrap in [[wikilink]]",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "unwrap-wikilink",
        "Unwrap [[wikilink]]",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "wrap-mustache",
        "Wrap in {{mustache}}",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "unwrap-mustache",
        "Unwrap {{mustache}}",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "wrap-highlight",
        "Wrap in ==highlight==",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "unwrap-highlight",
        "Unwrap ==highlight==",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "wrap-superscript",
        "Wrap in <sup>superscript</sup>",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "unwrap-superscript",
        "Unwrap <sup>superscript</sup>",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "wrap-subscript",
        "Wrap in <sub>subscript</sub>",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "unwrap-subscript",
        "Unwrap <sub>subscript</sub>",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "wrap-underline",
        "Wrap in <u>underline</u>",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "unwrap-underline",
        "Unwrap <u>underline</u>",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "wrap-block-comment",
        "Wrap in /* block comment */",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "unwrap-block-comment",
        "Unwrap /* block comment */",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "wrap-html-comment",
        "Wrap in <!-- HTML comment -->",
        "Wrap / Unwrap",
        Replace,
    ),
    info(
        "unwrap-html-comment",
        "Unwrap <!-- HTML comment -->",
        "Wrap / Unwrap",
        Replace,
    ),
    // -- Lines ------------------------------------------------------------
    info("lines-sort-asc", "Sort lines A→Z", "Lines", Replace),
    info("lines-sort-desc", "Sort lines Z→A", "Lines", Replace),
    info(
        "lines-sort-case-sensitive",
        "Sort lines (case-sensitive)",
        "Lines",
        Replace,
    ),
    info(
        "lines-sort-length",
        "Sort lines by length",
        "Lines",
        Replace,
    ),
    info(
        "lines-sort-length-desc",
        "Sort lines by length, longest first",
        "Lines",
        Replace,
    ),
    info(
        "lines-sort-numeric",
        "Sort lines numerically",
        "Lines",
        Replace,
    ),
    info(
        "lines-sort-unique",
        "Sort lines and remove duplicates",
        "Lines",
        Replace,
    ),
    info("lines-dedupe", "Remove duplicate lines", "Lines", Replace),
    info("lines-remove-empty", "Remove empty lines", "Lines", Replace),
    info("lines-reverse", "Reverse line order", "Lines", Replace),
    info("lines-shuffle", "Shuffle lines", "Lines", Replace),
    info("lines-trim", "Trim each line", "Lines", Replace),
    info(
        "lines-collapse-whitespace",
        "Collapse whitespace in each line",
        "Lines",
        Replace,
    ),
    info("lines-number", "Number lines", "Lines", Replace),
    info(
        "lines-remove-numbers",
        "Remove line numbers",
        "Lines",
        Replace,
    ),
    info("lines-align-equals", "Align on =", "Lines", Replace),
    info("lines-align-colon", "Align on :", "Lines", Replace),
    info("lines-align-comma", "Align on ,", "Lines", Replace),
    info("lines-align-pipe", "Align on |", "Lines", Replace),
    info("lines-align-semicolon", "Align on ;", "Lines", Replace),
    info(
        "lines-toggle-semicolon",
        "Toggle trailing ; on each line",
        "Lines",
        Replace,
    ),
    info(
        "lines-toggle-period",
        "Toggle trailing . on each line",
        "Lines",
        Replace,
    ),
    info(
        "lines-toggle-comma",
        "Toggle trailing , on each line",
        "Lines",
        Replace,
    ),
    info(
        "lines-markdown-quote",
        "Markdown blockquote lines",
        "Lines",
        Replace,
    ),
    info(
        "lines-markdown-list",
        "Markdown list lines",
        "Lines",
        Replace,
    ),
    info(
        "lines-markdown-checkbox",
        "Markdown checkbox lines (toggle)",
        "Lines",
        Replace,
    ),
    info(
        "lines-heading-cycle",
        "Cycle markdown heading level",
        "Lines",
        Replace,
    ),
    info(
        "lines-center",
        "Center lines (80 columns)",
        "Lines",
        Replace,
    ),
    info(
        "lines-hard-wrap-80",
        "Hard-wrap at 80 columns",
        "Lines",
        Replace,
    ),
    info(
        "lines-unwrap-paragraphs",
        "Unwrap paragraphs",
        "Lines",
        Replace,
    ),
    info(
        "lines-split-comma",
        "Split on commas into lines",
        "Lines",
        Replace,
    ),
    info(
        "lines-split-semicolon",
        "Split on semicolons into lines",
        "Lines",
        Replace,
    ),
    info("lines-capitalize", "Capitalize each line", "Lines", Replace),
    info("lines-lower", "Lowercase each line", "Lines", Replace),
    info("lines-upper", "Uppercase each line", "Lines", Replace),
    info(
        "words-reverse",
        "Reverse word order in each line",
        "Lines",
        Replace,
    ),
    info(
        "words-dedupe",
        "Remove duplicate words in each line",
        "Lines",
        Replace,
    ),
    info("words-sort", "Sort words in each line", "Lines", Replace),
    // -- Extract ----------------------------------------------------------
    info("extract-urls", "Extract URLs", "Extract", Extract),
    info(
        "extract-emails",
        "Extract email addresses",
        "Extract",
        Extract,
    ),
    info("extract-uuids", "Extract UUIDs", "Extract", Extract),
    info(
        "extract-semver",
        "Extract semantic versions",
        "Extract",
        Extract,
    ),
    info(
        "extract-hex-colors",
        "Extract hex colors",
        "Extract",
        Extract,
    ),
    info("extract-ips", "Extract IP addresses", "Extract", Extract),
    info("extract-numbers", "Extract numbers", "Extract", Extract),
    info("extract-hashtags", "Extract hashtags", "Extract", Extract),
    info("extract-mentions", "Extract @mentions", "Extract", Extract),
    info(
        "extract-file-paths",
        "Extract file paths",
        "Extract",
        Extract,
    ),
    // -- Copy As ----------------------------------------------------------
    info(
        "copy-as-json",
        "Copy as JSON string",
        "Copy As",
        TransformKind::Copy,
    ),
    info(
        "copy-as-sql",
        "Copy as SQL string",
        "Copy As",
        TransformKind::Copy,
    ),
    info(
        "copy-as-shell",
        "Copy as shell-quoted",
        "Copy As",
        TransformKind::Copy,
    ),
    info(
        "copy-as-csv",
        "Copy as CSV field",
        "Copy As",
        TransformKind::Copy,
    ),
    info(
        "copy-as-toml",
        "Copy as TOML string",
        "Copy As",
        TransformKind::Copy,
    ),
    info(
        "copy-as-yaml",
        "Copy as YAML scalar",
        "Copy As",
        TransformKind::Copy,
    ),
    info(
        "copy-as-python",
        "Copy as Python string",
        "Copy As",
        TransformKind::Copy,
    ),
    info(
        "copy-as-c",
        "Copy as C string",
        "Copy As",
        TransformKind::Copy,
    ),
    info(
        "copy-as-go-raw",
        "Copy as Go raw string",
        "Copy As",
        TransformKind::Copy,
    ),
    info(
        "copy-as-rust-raw",
        "Copy as Rust raw string",
        "Copy As",
        TransformKind::Copy,
    ),
    info(
        "copy-as-markdown-block",
        "Copy as markdown code block",
        "Copy As",
        TransformKind::Copy,
    ),
    info(
        "copy-as-blockquote",
        "Copy as markdown blockquote",
        "Copy As",
        TransformKind::Copy,
    ),
    info(
        "copy-as-quoted",
        "Copy as \"quoted\"",
        "Copy As",
        TransformKind::Copy,
    ),
    info(
        "copy-as-xml",
        "Copy as XML-escaped text",
        "Copy As",
        TransformKind::Copy,
    ),
];

/// The full transform catalog, in picker display order.
pub fn catalog() -> Vec<TransformInfo> {
    CATALOG.to_vec()
}

/// Look up one catalog entry by id.
pub fn find(id: &str) -> Option<TransformInfo> {
    CATALOG.iter().copied().find(|t| t.id == id)
}

/// Distinct categories in catalog order, for grouped picker rendering.
pub fn categories() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for t in CATALOG {
        if !out.contains(&t.category) {
            out.push(t.category);
        }
    }
    out
}

/// Fuzzy-ish picker search: case-insensitive substring match over id,
/// title and category. An empty query returns the whole catalog.
pub fn search(query: &str) -> Vec<TransformInfo> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return catalog();
    }
    CATALOG
        .iter()
        .copied()
        .filter(|t| {
            t.id.contains(&q)
                || t.title.to_lowercase().contains(&q)
                || t.category.to_lowercase().contains(&q)
        })
        .collect()
}

/// Apply the transform `id` to `text`.
///
/// Errors are human-readable and safe to show in a status line: unknown
/// id, empty selection, malformed encoded input, or an unwrap whose
/// delimiters are not present. Extract transforms return `Ok("")` when
/// nothing matches.
pub fn apply(id: &str, text: &str) -> Result<String, String> {
    apply_with_seed(id, text, default_seed(text))
}

/// Like [`apply`], with an explicit seed for `lines-shuffle` (ignored by
/// every other transform). Same seed + same text = same shuffle, so a
/// surface can offer "shuffle again" by bumping the seed.
pub fn apply_with_seed(id: &str, text: &str, seed: u64) -> Result<String, String> {
    let entry = find(id).ok_or_else(|| format!("unknown transform: {id}"))?;
    if entry.needs_selection && text.is_empty() {
        return Err("selection is empty".to_string());
    }
    match id {
        // Case
        "case-upper" => Ok(text.to_uppercase()),
        "case-lower" => Ok(text.to_lowercase()),
        "case-title" => Ok(title_case(text)),
        "case-sentence" => Ok(sentence_case(text)),
        "case-constant" => Ok(words(text)
            .iter()
            .map(|w| w.to_uppercase())
            .collect::<Vec<_>>()
            .join("_")),
        "case-snake" => Ok(words(text).join("_")),
        "case-kebab" => Ok(words(text).join("-")),
        "case-camel" => Ok(camel_case(text, false)),
        "case-pascal" => Ok(camel_case(text, true)),
        "case-train" => Ok(words(text)
            .iter()
            .map(|w| capitalize(w))
            .collect::<Vec<_>>()
            .join("-")),
        "case-dot" => Ok(words(text).join(".")),
        "case-path" => Ok(words(text).join("/")),
        "case-alternating" => Ok(alternating_case(text)),
        "case-slug" => Ok(words(text).join("-")),
        "case-swap" => Ok(text
            .chars()
            .flat_map(|c| {
                if c.is_uppercase() {
                    c.to_lowercase().collect::<Vec<_>>()
                } else {
                    c.to_uppercase().collect::<Vec<_>>()
                }
            })
            .collect()),
        // Encode / decode
        "encode-base64" => Ok(base64_encode(text.as_bytes())),
        "decode-base64" => base64_decode(text).and_then(utf8),
        "encode-url" => Ok(url_encode(text)),
        "decode-url" => url_decode(text).and_then(utf8),
        "encode-hex" => Ok(text.bytes().map(|b| format!("{b:02x}")).collect()),
        "decode-hex" => hex_decode(text).and_then(utf8),
        "encode-binary" => Ok(text
            .bytes()
            .map(|b| format!("{b:08b}"))
            .collect::<Vec<_>>()
            .join(" ")),
        "decode-binary" => binary_decode(text).and_then(utf8),
        "rot13" => Ok(text.chars().map(rot13_char).collect()),
        "escape-html" => Ok(html_escape(text)),
        "unescape-html" => html_unescape(text),
        "escape-unicode" => Ok(unicode_escape(text)),
        "unescape-unicode" => unicode_unescape(text),
        "escape-regex" => Ok(regex_escape(text)),
        // Lines
        "lines-sort-asc" => Ok(map_lines(text, |mut l| {
            l.sort_by(|a, b| ci(a).cmp(&ci(b)).then_with(|| a.cmp(b)));
            l
        })),
        "lines-sort-desc" => Ok(map_lines(text, |mut l| {
            l.sort_by(|a, b| ci(b).cmp(&ci(a)).then_with(|| b.cmp(a)));
            l
        })),
        "lines-sort-case-sensitive" => Ok(map_lines(text, |mut l| {
            l.sort();
            l
        })),
        "lines-sort-length" => Ok(map_lines(text, |mut l| {
            l.sort_by(|a, b| {
                a.chars()
                    .count()
                    .cmp(&b.chars().count())
                    .then_with(|| ci(a).cmp(&ci(b)))
            });
            l
        })),
        "lines-sort-length-desc" => Ok(map_lines(text, |mut l| {
            l.sort_by(|a, b| {
                b.chars()
                    .count()
                    .cmp(&a.chars().count())
                    .then_with(|| ci(a).cmp(&ci(b)))
            });
            l
        })),
        "lines-sort-numeric" => Ok(map_lines(text, sort_numeric)),
        "lines-sort-unique" => Ok(map_lines(text, |mut l| {
            l.sort_by(|a, b| ci(a).cmp(&ci(b)).then_with(|| a.cmp(b)));
            l.dedup();
            l
        })),
        "lines-dedupe" => Ok(map_lines(text, |l| dedupe(l.into_iter()))),
        "lines-remove-empty" => Ok(map_lines(text, |l| {
            l.into_iter().filter(|s| !s.trim().is_empty()).collect()
        })),
        "lines-reverse" => Ok(map_lines(text, |mut l| {
            l.reverse();
            l
        })),
        "lines-shuffle" => Ok(shuffle_lines(text, seed)),
        "lines-trim" => Ok(each_line(text, |l| l.trim().to_string())),
        "lines-collapse-whitespace" => Ok(each_line(text, |l| {
            l.split_whitespace().collect::<Vec<_>>().join(" ")
        })),
        "lines-number" => Ok(number_lines(text)),
        "lines-remove-numbers" => Ok(each_line(text, |l| strip_line_number(l).to_string())),
        "lines-align-equals" => Ok(align_on(text, '=')),
        "lines-align-colon" => Ok(align_on(text, ':')),
        "lines-align-comma" => Ok(align_on(text, ',')),
        "lines-align-pipe" => Ok(align_on(text, '|')),
        "lines-align-semicolon" => Ok(align_on(text, ';')),
        "lines-toggle-semicolon" => Ok(toggle_trailing(text, ';')),
        "lines-toggle-period" => Ok(toggle_trailing(text, '.')),
        "lines-toggle-comma" => Ok(toggle_trailing(text, ',')),
        "lines-markdown-quote" => Ok(markdown_quote(text)),
        "lines-markdown-list" => Ok(each_line(text, |l| {
            let t = l.trim_start();
            if t.is_empty() || t.starts_with("- ") || t.starts_with("* ") {
                l.to_string()
            } else {
                format!("- {t}")
            }
        })),
        "lines-markdown-checkbox" => Ok(each_line(text, toggle_checkbox)),
        "lines-heading-cycle" => Ok(each_line(text, cycle_heading)),
        "lines-center" => Ok(center_lines(text)),
        "lines-hard-wrap-80" => Ok(hard_wrap(text, 80)),
        "lines-unwrap-paragraphs" => Ok(unwrap_paragraphs(text)),
        "lines-split-comma" => Ok(split_into_lines(text, ',')),
        "lines-split-semicolon" => Ok(split_into_lines(text, ';')),
        "lines-capitalize" => Ok(each_line(text, |l| capitalize_line(l))),
        "lines-lower" => Ok(each_line(text, |l| l.to_lowercase())),
        "lines-upper" => Ok(each_line(text, |l| l.to_uppercase())),
        "words-reverse" => Ok(each_line(text, |l| {
            l.split_whitespace().rev().collect::<Vec<_>>().join(" ")
        })),
        "words-dedupe" => Ok(each_line(text, |l| {
            dedupe(l.split_whitespace().map(|w| w.to_string())).join(" ")
        })),
        "words-sort" => Ok(each_line(text, |l| {
            let mut w: Vec<&str> = l.split_whitespace().collect();
            w.sort_by(|a, b| ci(a).cmp(&ci(b)).then_with(|| a.cmp(b)));
            w.join(" ")
        })),
        // Extract
        "extract-urls" => Ok(join_extract(extract_urls(text))),
        "extract-emails" => Ok(join_extract(extract_emails(text))),
        "extract-uuids" => Ok(join_extract(extract_uuids(text))),
        "extract-semver" => Ok(join_extract(extract_semver(text))),
        "extract-hex-colors" => Ok(join_extract(extract_hex_colors(text))),
        "extract-ips" => Ok(join_extract(extract_ips(text))),
        "extract-numbers" => Ok(join_extract(extract_numbers(text))),
        "extract-hashtags" => Ok(join_extract(extract_tagged(text, '#'))),
        "extract-mentions" => Ok(join_extract(extract_tagged(text, '@'))),
        "extract-file-paths" => Ok(join_extract(extract_file_paths(text))),
        // Copy As
        "copy-as-json" => Ok(json_string(text)),
        "copy-as-sql" => Ok(format!("'{}'", text.replace('\'', "''"))),
        "copy-as-shell" => Ok(shell_quote(text)),
        "copy-as-csv" => Ok(format!("\"{}\"", text.replace('"', "\"\""))),
        "copy-as-toml" => Ok(json_string(text)),
        "copy-as-yaml" => Ok(yaml_scalar(text)),
        "copy-as-python" => Ok(python_string(text)),
        "copy-as-c" => Ok(c_string(text)),
        "copy-as-go-raw" => Ok(go_raw_string(text)),
        "copy-as-rust-raw" => Ok(rust_raw_string(text)),
        "copy-as-markdown-block" => Ok(markdown_code_block(text)),
        "copy-as-blockquote" => Ok(markdown_quote(text)),
        "copy-as-quoted" => Ok(json_string(text)),
        "copy-as-xml" => Ok(html_escape(text)),
        // Wrap / unwrap dispatch by suffix.
        _ => {
            if let Some(name) = id.strip_prefix("wrap-") {
                let (open, close) =
                    wrap_pair(name).ok_or_else(|| format!("unknown transform: {id}"))?;
                Ok(format!("{open}{text}{close}"))
            } else if let Some(name) = id.strip_prefix("unwrap-") {
                let (open, close) =
                    wrap_pair(name).ok_or_else(|| format!("unknown transform: {id}"))?;
                unwrap(text, open, close)
            } else {
                Err(format!("unknown transform: {id}"))
            }
        }
    }
}

/// Delimiter pair for a wrap/unwrap suffix (`wrap-parens` → `("(", ")")`).
fn wrap_pair(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "single-quotes" => ("'", "'"),
        "double-quotes" => ("\"", "\""),
        "backticks" => ("`", "`"),
        "parens" => ("(", ")"),
        "brackets" => ("[", "]"),
        "braces" => ("{", "}"),
        "angle" => ("<", ">"),
        "bold" => ("**", "**"),
        "italic" => ("*", "*"),
        "strike" => ("~~", "~~"),
        "wikilink" => ("[[", "]]"),
        "mustache" => ("{{", "}}"),
        "highlight" => ("==", "=="),
        "superscript" => ("<sup>", "</sup>"),
        "subscript" => ("<sub>", "</sub>"),
        "underline" => ("<u>", "</u>"),
        "block-comment" => ("/* ", " */"),
        "html-comment" => ("<!-- ", " -->"),
        _ => return None,
    })
}

fn unwrap(text: &str, open: &str, close: &str) -> Result<String, String> {
    let inner = text
        .strip_prefix(open)
        .and_then(|t| t.strip_suffix(close))
        .filter(|_| text.len() >= open.len() + close.len());
    match inner {
        Some(inner) => Ok(inner.to_string()),
        None => Err(format!("selection is not wrapped in {open}…{close}")),
    }
}

// ---------------------------------------------------------------------------
// Case helpers
// ---------------------------------------------------------------------------

/// Split into lowercase words: boundaries at non-alphanumerics and at
/// camel humps (`fooBar` → `foo`, `bar`; `HTTPServer` → `http`, `server`).
fn words(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if c.is_uppercase() && !cur.is_empty() {
            let prev = chars[i - 1];
            let next_is_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            if prev.is_lowercase()
                || prev.is_ascii_digit()
                || (prev.is_uppercase() && next_is_lower)
            {
                out.push(std::mem::take(&mut cur));
            }
        }
        cur.extend(c.to_lowercase());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

fn camel_case(text: &str, pascal: bool) -> String {
    words(text)
        .iter()
        .enumerate()
        .map(|(i, w)| {
            if i == 0 && !pascal {
                w.clone()
            } else {
                capitalize(w)
            }
        })
        .collect()
}

fn title_case(text: &str) -> String {
    text.split_whitespace()
        .map(|w| capitalize(&w.to_lowercase()))
        .collect::<Vec<_>>()
        .join(" ")
}

fn sentence_case(text: &str) -> String {
    let lower = text.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    let mut capitalize_next = true;
    for c in lower.chars() {
        if capitalize_next && c.is_alphabetic() {
            out.extend(c.to_uppercase());
            capitalize_next = false;
        } else {
            out.push(c);
            if matches!(c, '.' | '!' | '?') {
                capitalize_next = true;
            }
        }
    }
    out
}

fn alternating_case(text: &str) -> String {
    let mut upper = false;
    text.chars()
        .flat_map(|c| {
            if c.is_alphabetic() {
                upper = !upper;
                if upper {
                    c.to_lowercase().collect::<Vec<_>>()
                } else {
                    c.to_uppercase().collect::<Vec<_>>()
                }
            } else {
                vec![c]
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Codecs (hand-rolled, std-only)
// ---------------------------------------------------------------------------

fn utf8(bytes: Vec<u8>) -> Result<String, String> {
    String::from_utf8(bytes).map_err(|_| "decoded bytes are not valid UTF-8".to_string())
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
    let clean: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.is_empty() || clean.len() % 4 != 0 {
        return Err("invalid base64: length must be a multiple of 4".to_string());
    }
    let value = |b: u8| -> Result<u32, String> {
        match b {
            b'A'..=b'Z' => Ok((b - b'A') as u32),
            b'a'..=b'z' => Ok((b - b'a' + 26) as u32),
            b'0'..=b'9' => Ok((b - b'0' + 52) as u32),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(format!("invalid base64 character: {}", b as char)),
        }
    };
    let mut out = Vec::with_capacity(clean.len() / 4 * 3);
    for (i, chunk) in clean.chunks(4).enumerate() {
        let last = i == clean.len() / 4 - 1;
        let pad = chunk.iter().filter(|&&b| b == b'=').count();
        if pad > 0 && (!last || pad > 2 || chunk[4 - pad..].iter().any(|&b| b != b'=')) {
            return Err("invalid base64 padding".to_string());
        }
        let mut n: u32 = 0;
        for &b in chunk {
            n = (n << 6) | if b == b'=' { 0 } else { value(b)? };
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Ok(out)
}

fn url_encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Percent-decoding; `+` decodes to a space (form encoding).
fn url_decode(text: &str) -> Result<Vec<u8>, String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = bytes
                    .get(i + 1..i + 3)
                    .ok_or("truncated % escape in URL encoding")?;
                let s = std::str::from_utf8(hex).map_err(|_| "invalid % escape")?;
                out.push(u8::from_str_radix(s, 16).map_err(|_| format!("invalid % escape: %{s}"))?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    Ok(out)
}

fn hex_decode(text: &str) -> Result<Vec<u8>, String> {
    let clean: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let clean = clean.strip_prefix("0x").unwrap_or(&clean);
    if !clean.is_ascii() {
        return Err("invalid hex: non-ASCII input".to_string());
    }
    if clean.is_empty() || clean.len() % 2 != 0 {
        return Err("invalid hex: expected an even number of hex digits".to_string());
    }
    (0..clean.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&clean[i..i + 2], 16)
                .map_err(|_| format!("invalid hex digits: {}", &clean[i..i + 2]))
        })
        .collect()
}

fn binary_decode(text: &str) -> Result<Vec<u8>, String> {
    if !text.is_ascii() {
        return Err("invalid binary: non-ASCII input".to_string());
    }
    let groups: Vec<&str> = if text.contains(char::is_whitespace) {
        text.split_whitespace().collect()
    } else if text.len() % 8 == 0 && !text.is_empty() {
        (0..text.len())
            .step_by(8)
            .map(|i| &text[i..i + 8])
            .collect()
    } else {
        return Err(
            "invalid binary: expected space-separated bytes or a multiple of 8 bits".into(),
        );
    };
    groups
        .iter()
        .map(|g| {
            if g.len() > 8 || !g.chars().all(|c| c == '0' || c == '1') {
                return Err(format!("invalid binary byte: {g}"));
            }
            u8::from_str_radix(g, 2).map_err(|_| format!("invalid binary byte: {g}"))
        })
        .collect()
}

fn rot13_char(c: char) -> char {
    match c {
        'a'..='z' => (((c as u8 - b'a' + 13) % 26) + b'a') as char,
        'A'..='Z' => (((c as u8 - b'A' + 13) % 26) + b'A') as char,
        _ => c,
    }
}

fn html_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

fn html_unescape(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let end = tail.find(';').filter(|&e| e <= 12).ok_or_else(|| {
            format!(
                "unterminated HTML entity near: {}",
                tail.chars().take(12).collect::<String>()
            )
        })?;
        let entity = &tail[1..end];
        let decoded: char = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            "nbsp" => '\u{00a0}',
            _ => {
                let code = if let Some(hex) = entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                {
                    u32::from_str_radix(hex, 16)
                } else if let Some(dec) = entity.strip_prefix('#') {
                    dec.parse::<u32>()
                } else {
                    return Err(format!("unknown HTML entity: &{entity};"));
                }
                .map_err(|_| format!("invalid HTML entity: &{entity};"))?;
                char::from_u32(code).ok_or_else(|| format!("invalid HTML entity: &{entity};"))?
            }
        };
        out.push(decoded);
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// `\uXXXX` for non-ASCII/control characters (surrogate pairs above the
/// BMP); printable ASCII passes through untouched.
fn unicode_escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let n = c as u32;
        if (0x20..0x7f).contains(&n) {
            out.push(c);
        } else if n <= 0xffff {
            out.push_str(&format!("\\u{n:04x}"));
        } else {
            let v = n - 0x1_0000;
            out.push_str(&format!(
                "\\u{:04x}\\u{:04x}",
                0xd800 + (v >> 10),
                0xdc00 + (v & 0x3ff)
            ));
        }
    }
    out
}

/// Inverse of [`unicode_escape`]; also accepts `\u{…}`, `\xXX`, `\n`, `\t`,
/// `\r` and `\\`. Any other escape is an error rather than a guess.
fn unicode_unescape(text: &str) -> Result<String, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let hex_at = |chars: &[char], start: usize, len: usize| -> Result<u32, String> {
        let s: String = chars
            .get(start..start + len)
            .ok_or("truncated unicode escape")?
            .iter()
            .collect();
        u32::from_str_radix(&s, 16).map_err(|_| format!("invalid unicode escape: {s}"))
    };
    while i < chars.len() {
        if chars[i] != '\\' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let esc = *chars.get(i + 1).ok_or("trailing backslash")?;
        match esc {
            'n' => {
                out.push('\n');
                i += 2;
            }
            't' => {
                out.push('\t');
                i += 2;
            }
            'r' => {
                out.push('\r');
                i += 2;
            }
            '\\' => {
                out.push('\\');
                i += 2;
            }
            'x' => {
                let n = hex_at(&chars, i + 2, 2)?;
                out.push(char::from_u32(n).ok_or("invalid \\x escape")?);
                i += 4;
            }
            'u' if chars.get(i + 2) == Some(&'{') => {
                let close = chars[i + 3..]
                    .iter()
                    .position(|&c| c == '}')
                    .map(|p| i + 3 + p)
                    .ok_or("unterminated \\u{…} escape")?;
                let s: String = chars[i + 3..close].iter().collect();
                let n = u32::from_str_radix(&s, 16)
                    .map_err(|_| format!("invalid unicode escape: \\u{{{s}}}"))?;
                out.push(char::from_u32(n).ok_or("unicode escape out of range")?);
                i = close + 1;
            }
            'u' => {
                let n = hex_at(&chars, i + 2, 4)?;
                i += 6;
                if (0xd800..0xdc00).contains(&n) {
                    // High surrogate: a low surrogate must follow.
                    if chars.get(i) == Some(&'\\') && chars.get(i + 1) == Some(&'u') {
                        let lo = hex_at(&chars, i + 2, 4)?;
                        if (0xdc00..0xe000).contains(&lo) {
                            let cp = 0x1_0000 + ((n - 0xd800) << 10) + (lo - 0xdc00);
                            out.push(char::from_u32(cp).ok_or("unicode escape out of range")?);
                            i += 6;
                            continue;
                        }
                    }
                    return Err("unpaired high surrogate in unicode escape".into());
                }
                out.push(char::from_u32(n).ok_or("unicode escape out of range")?);
            }
            other => return Err(format!("unsupported escape: \\{other}")),
        }
    }
    Ok(out)
}

fn regex_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '.'
                | '+'
                | '*'
                | '?'
                | '('
                | ')'
                | '|'
                | '['
                | ']'
                | '{'
                | '}'
                | '^'
                | '$'
                | '#'
                | '&'
                | '-'
                | '~'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

// ---------------------------------------------------------------------------
// Line operations. All preserve a trailing newline if the input had one.
// ---------------------------------------------------------------------------

fn ci(s: &str) -> String {
    s.to_lowercase()
}

fn lines_of(text: &str) -> Vec<String> {
    text.lines().map(|l| l.to_string()).collect()
}

fn join_like(original: &str, lines: Vec<String>) -> String {
    let mut out = lines.join("\n");
    if original.ends_with('\n') && !out.is_empty() {
        out.push('\n');
    }
    out
}

fn map_lines(text: &str, f: impl FnOnce(Vec<String>) -> Vec<String>) -> String {
    join_like(text, f(lines_of(text)))
}

fn each_line(text: &str, f: impl Fn(&str) -> String) -> String {
    map_lines(text, |lines| lines.iter().map(|l| f(l)).collect())
}

fn dedupe(items: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    items.filter(|item| seen.insert(item.clone())).collect()
}

fn sort_numeric(mut lines: Vec<String>) -> Vec<String> {
    let key = |l: &str| -> Option<f64> {
        let start = l.find(|c: char| c.is_ascii_digit() || c == '-' || c == '.')?;
        let num: String = l[start..]
            .chars()
            .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))
            .collect();
        num.parse::<f64>().ok()
    };
    lines.sort_by(|a, b| match (key(a), key(b)) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => ci(a).cmp(&ci(b)),
    });
    lines
}

fn default_seed(text: &str) -> u64 {
    // FNV-1a over the content: same selection shuffles the same way.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash | 1
}

/// Deterministic Fisher–Yates shuffle driven by a xorshift64* PRNG.
pub fn shuffle_lines(text: &str, seed: u64) -> String {
    map_lines(text, |mut lines| {
        let mut state = if seed == 0 {
            0x9e37_79b9_7f4a_7c15
        } else {
            seed
        };
        let mut next = move || {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            state.wrapping_mul(0x2545_f491_4f6c_dd1d)
        };
        for i in (1..lines.len()).rev() {
            let j = (next() % (i as u64 + 1)) as usize;
            lines.swap(i, j);
        }
        lines
    })
}

fn number_lines(text: &str) -> String {
    let lines = lines_of(text);
    let width = lines.len().to_string().len();
    join_like(
        text,
        lines
            .iter()
            .enumerate()
            .map(|(i, l)| format!("{:>width$}. {l}", i + 1))
            .collect(),
    )
}

fn strip_line_number(line: &str) -> &str {
    let trimmed = line.trim_start();
    let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return line;
    }
    let rest = &trimmed[digits..];
    let rest = rest
        .strip_prefix(|c| matches!(c, '.' | ')' | ':' | '-'))
        .unwrap_or(rest);
    rest.strip_prefix(' ').unwrap_or(rest)
}

fn align_on(text: &str, delim: char) -> String {
    let lines = lines_of(text);
    let width = lines
        .iter()
        .filter_map(|l| l.find(delim).map(|p| l[..p].trim_end().chars().count()))
        .max()
        .unwrap_or(0);
    join_like(
        text,
        lines
            .iter()
            .map(|l| match l.find(delim) {
                Some(p) => {
                    let left = l[..p].trim_end();
                    let right = l[p + delim.len_utf8()..].trim_start();
                    let pad = width - left.chars().count();
                    format!("{left}{}{delim} {right}", " ".repeat(pad))
                }
                None => l.clone(),
            })
            .collect(),
    )
}

fn toggle_trailing(text: &str, ch: char) -> String {
    each_line(text, |l| {
        if l.trim().is_empty() {
            l.to_string()
        } else if let Some(stripped) = l.strip_suffix(ch) {
            stripped.to_string()
        } else {
            format!("{l}{ch}")
        }
    })
}

fn markdown_quote(text: &str) -> String {
    each_line(text, |l| {
        if l.is_empty() {
            ">".to_string()
        } else if l.starts_with('>') {
            l.to_string()
        } else {
            format!("> {l}")
        }
    })
}

fn toggle_checkbox(line: &str) -> String {
    let t = line.trim_start();
    if let Some(rest) = t.strip_prefix("- [ ] ") {
        format!("- [x] {rest}")
    } else if let Some(rest) = t
        .strip_prefix("- [x] ")
        .or_else(|| t.strip_prefix("- [X] "))
    {
        format!("- [ ] {rest}")
    } else if t.is_empty() {
        line.to_string()
    } else {
        format!("- [ ] {t}")
    }
}

fn cycle_heading(line: &str) -> String {
    let hashes = line.chars().take_while(|&c| c == '#').count();
    let body = line[hashes..].trim_start();
    if body.is_empty() {
        return line.to_string();
    }
    if hashes >= 6 {
        body.to_string()
    } else {
        format!("{} {body}", "#".repeat(hashes + 1))
    }
}

fn center_lines(text: &str) -> String {
    let lines = lines_of(text);
    let longest = lines
        .iter()
        .map(|l| l.trim().chars().count())
        .max()
        .unwrap_or(0);
    let width = longest.max(80);
    join_like(
        text,
        lines
            .iter()
            .map(|l| {
                let t = l.trim();
                if t.is_empty() {
                    String::new()
                } else {
                    let pad = (width - t.chars().count()) / 2;
                    format!("{}{t}", " ".repeat(pad))
                }
            })
            .collect(),
    )
}

fn hard_wrap(text: &str, width: usize) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let indent_len = line.len() - line.trim_start().len();
        let indent = &line[..indent_len];
        let body = line.trim();
        if body.is_empty() {
            out.push(String::new());
            continue;
        }
        let mut cur = String::from(indent);
        for word in body.split_whitespace() {
            let mut word = word;
            // Hard-split a single word longer than a whole line.
            while indent.len() + word.chars().count() > width && cur.trim().is_empty() {
                let take = width.saturating_sub(indent.len()).max(1);
                let cut: String = word.chars().take(take).collect();
                out.push(format!("{indent}{cut}"));
                word = &word[cut.len()..];
            }
            if cur.trim().is_empty() {
                cur.push_str(word);
            } else if cur.chars().count() + 1 + word.chars().count() <= width {
                cur.push(' ');
                cur.push_str(word);
            } else {
                out.push(std::mem::replace(&mut cur, format!("{indent}{word}")));
            }
        }
        out.push(cur);
    }
    join_like(text, out)
}

fn unwrap_paragraphs(text: &str) -> String {
    let mut paragraphs: Vec<String> = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !cur.is_empty() {
                paragraphs.push(cur.join(" "));
                cur.clear();
            }
        } else {
            cur.push(line.trim());
        }
    }
    if !cur.is_empty() {
        paragraphs.push(cur.join(" "));
    }
    join_like(text, paragraphs)
}

fn split_into_lines(text: &str, delim: char) -> String {
    let parts: Vec<String> = text
        .split(delim)
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    join_like(text, parts)
}

fn capitalize_line(line: &str) -> String {
    let mut seen_alpha = false;
    line.chars()
        .flat_map(|c| {
            if !seen_alpha && c.is_alphabetic() {
                seen_alpha = true;
                c.to_uppercase().collect::<Vec<_>>()
            } else {
                vec![c]
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Extract scanners: simple, allocation-light, no regex. Results are
// de-duplicated in first-seen order and joined one per line.
// ---------------------------------------------------------------------------

fn join_extract(matches: Vec<String>) -> String {
    dedupe(matches.into_iter()).join("\n")
}

/// Whitespace-delimited tokens with surrounding punctuation/quotes trimmed.
fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split_whitespace().map(|t| {
        t.trim_matches(|c| {
            matches!(
                c,
                '<' | '>' | '"' | '\'' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';'
            )
        })
    })
}

fn extract_urls(text: &str) -> Vec<String> {
    tokens(text)
        .filter(|t| t.starts_with("http://") || t.starts_with("https://") || t.starts_with("www."))
        .map(|t| {
            t.trim_end_matches(|c| matches!(c, '.' | '!' | '?'))
                .to_string()
        })
        .collect()
}

fn extract_emails(text: &str) -> Vec<String> {
    tokens(text)
        .filter(|t| {
            let mut parts = t.splitn(2, '@');
            let (Some(local), Some(domain)) = (parts.next(), parts.next()) else {
                return false;
            };
            !local.is_empty()
                && local
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '+' | '%'))
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
                && domain
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-'))
        })
        .map(|t| t.trim_end_matches('.').to_string())
        .collect()
}

fn extract_uuids(text: &str) -> Vec<String> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    if b.len() < 36 {
        return out;
    }
    for i in 0..=b.len() - 36 {
        let w = &b[i..i + 36];
        let ok = w.iter().enumerate().all(|(j, &c)| {
            if matches!(j, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        });
        if ok {
            out.push(String::from_utf8_lossy(w).into_owned());
        }
    }
    out
}

fn extract_semver(text: &str) -> Vec<String> {
    tokens(text)
        .filter_map(|t| {
            let v = t
                .strip_prefix('v')
                .unwrap_or(t)
                .trim_end_matches(|c| matches!(c, '.' | ',' | ';'));
            let core = v.split(['-', '+']).next().unwrap_or(v);
            let nums: Vec<&str> = core.split('.').collect();
            let valid = nums.len() == 3
                && nums
                    .iter()
                    .all(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
            valid.then(|| v.to_string())
        })
        .collect()
}

fn extract_hex_colors(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '#' {
            let run = chars[i + 1..]
                .iter()
                .take_while(|c| c.is_ascii_hexdigit())
                .count();
            if matches!(run, 3 | 4 | 6 | 8) {
                out.push(chars[i..=i + run].iter().collect());
                i += run;
            }
        }
        i += 1;
    }
    out
}

fn extract_ips(text: &str) -> Vec<String> {
    tokens(text)
        .filter(|t| is_ipv4(t) || is_ipv6(t))
        .map(|t| t.to_string())
        .collect()
}

fn is_ipv4(t: &str) -> bool {
    let parts: Vec<&str> = t.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 3
                && p.chars().all(|c| c.is_ascii_digit())
                && p.parse::<u16>().is_ok_and(|n| n <= 255)
        })
}

fn is_ipv6(t: &str) -> bool {
    // Require "::" compression or a hex letter so times like 12:30:45 and
    // MAC-ish fragments do not match.
    t.matches(':').count() >= 2
        && (t.contains("::") || t.chars().any(|c| matches!(c, 'a'..='f' | 'A'..='F')))
        && t.split(':')
            .all(|g| g.len() <= 4 && g.chars().all(|c| c.is_ascii_hexdigit()))
}

fn extract_numbers(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let prev_ok = i == 0
            || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_' || chars[i - 1] == '.');
        let starts = chars[i].is_ascii_digit()
            || (chars[i] == '-' && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit()));
        if prev_ok && starts {
            let start = i;
            if chars[i] == '-' {
                i += 1;
            }
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            if i + 1 < chars.len() && chars[i] == '.' && chars[i + 1].is_ascii_digit() {
                i += 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i < chars.len() && matches!(chars[i], 'e' | 'E') {
                let mut j = i + 1;
                if j < chars.len() && matches!(chars[j], '+' | '-') {
                    j += 1;
                }
                if j < chars.len() && chars[j].is_ascii_digit() {
                    i = j;
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            out.push(chars[start..i].iter().collect());
        } else {
            i += 1;
        }
    }
    out
}

/// `#hashtags` or `@mentions`: marker not preceded by a word character
/// (so `a#b` and email addresses do not match), body of word characters.
fn extract_tagged(text: &str, marker: char) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let prev_ok = i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
        if chars[i] == marker && prev_ok {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            if i > start + 1 {
                out.push(chars[start..i].iter().collect());
                continue;
            }
        }
        i += 1;
    }
    out
}

fn extract_file_paths(text: &str) -> Vec<String> {
    tokens(text)
        .filter(|t| {
            let drive =
                t.len() > 2 && t.as_bytes()[1] == b':' && matches!(t.as_bytes()[2], b'/' | b'\\');
            let rooted = t.starts_with('/')
                || t.starts_with("./")
                || t.starts_with("../")
                || t.starts_with("~/");
            let has_sep = t.contains('/') || t.contains('\\');
            let has_ext = t
                .rsplit(['/', '\\'])
                .next()
                .is_some_and(|name| name.contains('.') && !name.starts_with('.'));
            drive || rooted || (has_sep && has_ext)
        })
        .map(|t| {
            t.trim_end_matches(|c| matches!(c, '.' | ',' | ';' | ':'))
                .to_string()
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Copy-as formatters
// ---------------------------------------------------------------------------

/// Double-quoted string with JSON escapes. Also valid as a TOML basic
/// string, a YAML double-quoted scalar body, and a generic quoted form.
fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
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
    out.push('"');
    out
}

fn shell_quote(text: &str) -> String {
    if text.is_empty() {
        return "''".to_string();
    }
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn yaml_scalar(text: &str) -> String {
    if text.contains('\n') {
        let mut out = String::from("|-\n");
        for line in text.lines() {
            out.push_str("  ");
            out.push_str(line);
            out.push('\n');
        }
        out.trim_end().to_string()
    } else {
        json_string(text)
    }
}

fn python_string(text: &str) -> String {
    // Prefer single quotes; switch to double when the text is full of them.
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for c in text.chars() {
        match c {
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

fn c_string(text: &str) -> String {
    let mut out = String::from("\"");
    for b in text.bytes() {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x20..=0x7e => out.push(b as char),
            // Octal, not \x: unambiguous length in C.
            _ => out.push_str(&format!("\\{b:03o}")),
        }
    }
    out.push('"');
    out
}

fn go_raw_string(text: &str) -> String {
    if text.contains('`') {
        // Raw strings cannot contain a backtick; fall back to an
        // interpreted Go string literal.
        json_string(text)
    } else {
        format!("`{text}`")
    }
}

fn rust_raw_string(text: &str) -> String {
    let mut hashes = 1usize;
    while text.contains(&format!("\"{}", "#".repeat(hashes))) {
        hashes += 1;
    }
    let pad = "#".repeat(hashes);
    format!("r{pad}\"{text}\"{pad}")
}

fn markdown_code_block(text: &str) -> String {
    let longest_run = text
        .split(|c| c != '`')
        .map(|run| run.len())
        .max()
        .unwrap_or(0);
    let fence = "`".repeat((longest_run + 1).max(3));
    format!("{fence}\n{}\n{fence}", text.trim_end_matches('\n'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(id: &str, text: &str) -> String {
        apply(id, text).unwrap_or_else(|e| panic!("{id} on {text:?}: {e}"))
    }

    #[test]
    fn catalog_ids_unique_and_all_dispatch() {
        let cat = catalog();
        assert!(cat.len() >= 120, "catalog shrank: {}", cat.len());
        let mut seen = HashSet::new();
        for t in &cat {
            assert!(seen.insert(t.id), "duplicate id {}", t.id);
            // Every catalog id must dispatch (error only from content).
            let r = apply(t.id, "hello world");
            assert!(
                r.is_ok() || !r.unwrap_err().starts_with("unknown transform"),
                "{} does not dispatch",
                t.id
            );
        }
        assert!(apply("nope", "x").is_err());
        assert!(apply("case-upper", "").is_err());
        assert_eq!(categories()[0], "Case");
        assert!(search("base64").iter().all(|t| t.id.contains("base64")));
    }

    #[test]
    fn case_family() {
        assert_eq!(run("case-snake", "HTTPServer config"), "http_server_config");
        assert_eq!(run("case-camel", "foo_bar baz"), "fooBarBaz");
        assert_eq!(run("case-pascal", "foo-bar"), "FooBar");
        assert_eq!(run("case-constant", "max retries"), "MAX_RETRIES");
        assert_eq!(run("case-train", "content type"), "Content-Type");
        assert_eq!(run("case-dot", "foo bar"), "foo.bar");
        assert_eq!(run("case-path", "foo bar"), "foo/bar");
        assert_eq!(run("case-slug", "Hello, World!"), "hello-world");
        assert_eq!(run("case-title", "the quick BROWN"), "The Quick Brown");
        assert_eq!(
            run("case-sentence", "HELLO WORLD. BYE NOW"),
            "Hello world. Bye now"
        );
        assert_eq!(run("case-alternating", "abcd"), "aBcD");
        assert_eq!(run("case-swap", "AbC"), "aBc");
    }

    #[test]
    fn codecs_round_trip() {
        for id_pair in [
            ("encode-base64", "decode-base64"),
            ("encode-url", "decode-url"),
            ("encode-hex", "decode-hex"),
            ("encode-binary", "decode-binary"),
            ("escape-html", "unescape-html"),
            ("escape-unicode", "unescape-unicode"),
        ] {
            let encoded = run(id_pair.0, "héllo <world> & \"friends\"");
            assert_eq!(
                run(id_pair.1, &encoded),
                "héllo <world> & \"friends\"",
                "{id_pair:?}"
            );
        }
        assert_eq!(run("encode-base64", "Man"), "TWFu");
        assert_eq!(run("rot13", "Hello"), "Uryyb");
        assert_eq!(run("escape-regex", "a.b*c"), "a\\.b\\*c");
        assert!(apply("decode-base64", "!!!").is_err());
        assert!(apply("decode-hex", "xyz").is_err());
        assert!(apply("decode-url", "%zz").is_err());
        assert_eq!(run("unescape-html", "&#65;&#x42;&amp;"), "AB&");
        assert_eq!(run("unescape-unicode", "\\u{1f600}"), "😀");
    }

    #[test]
    fn wrap_unwrap_pairs() {
        for t in catalog().iter().filter(|t| t.id.starts_with("wrap-")) {
            let wrapped = run(t.id, "x");
            let unwrap_id = t.id.replacen("wrap-", "unwrap-", 1);
            assert_eq!(run(&unwrap_id, &wrapped), "x", "{}", t.id);
        }
        assert!(apply("unwrap-parens", "no parens").is_err());
        assert_eq!(run("wrap-bold", "hi"), "**hi**");
    }

    #[test]
    fn line_operations() {
        assert_eq!(
            run("lines-sort-asc", "banana\nApple\ncherry\n"),
            "Apple\nbanana\ncherry\n"
        );
        assert_eq!(
            run("lines-sort-numeric", "item 10\nitem 2\nno number"),
            "item 2\nitem 10\nno number"
        );
        assert_eq!(run("lines-dedupe", "a\nb\na"), "a\nb");
        assert_eq!(run("lines-reverse", "a\nb"), "b\na");
        assert_eq!(run("lines-number", "a\nb"), "1. a\n2. b");
        assert_eq!(run("lines-remove-numbers", "1. a\n2) b"), "a\nb");
        assert_eq!(
            run("lines-align-equals", "a = 1\nlonger = 2"),
            "a      = 1\nlonger = 2"
        );
        assert_eq!(run("lines-toggle-semicolon", "a;\nb"), "a\nb;");
        assert_eq!(
            run("lines-markdown-checkbox", "task\n- [ ] done?"),
            "- [ ] task\n- [x] done?"
        );
        assert_eq!(
            run("lines-heading-cycle", "Title\n# Sub"),
            "# Title\n## Sub"
        );
        assert_eq!(
            run("lines-unwrap-paragraphs", "one\ntwo\n\nthree"),
            "one two\nthree"
        );
        assert_eq!(run("lines-split-comma", "a, b ,c"), "a\nb\nc");
        assert_eq!(run("words-sort", "pear apple"), "apple pear");
        assert_eq!(run("words-reverse", "one two"), "two one");
        let shuffled = apply_with_seed("lines-shuffle", "a\nb\nc\nd\ne", 42).unwrap();
        assert_eq!(
            shuffled,
            apply_with_seed("lines-shuffle", "a\nb\nc\nd\ne", 42).unwrap()
        );
        let mut sorted: Vec<&str> = shuffled.lines().collect();
        sorted.sort_unstable();
        assert_eq!(sorted, vec!["a", "b", "c", "d", "e"]);
        assert!(
            run("lines-hard-wrap-80", &"word ".repeat(30))
                .lines()
                .all(|l| l.len() <= 80)
        );
        assert!(run("lines-center", "hi").starts_with(&" ".repeat(39)));
    }

    #[test]
    fn extractors() {
        let text = "see https://example.com/a. mail bob@example.com or bob@example.com";
        assert_eq!(run("extract-urls", text), "https://example.com/a");
        assert_eq!(run("extract-emails", text), "bob@example.com");
        assert_eq!(
            run(
                "extract-uuids",
                "id 550e8400-e29b-41d4-a716-446655440000 end"
            ),
            "550e8400-e29b-41d4-a716-446655440000"
        );
        assert_eq!(
            run("extract-semver", "v1.2.3 and 4.5.6-beta.1"),
            "1.2.3\n4.5.6-beta.1"
        );
        assert_eq!(
            run("extract-hex-colors", "#fff #ff8800 #xyz"),
            "#fff\n#ff8800"
        );
        assert_eq!(
            run("extract-ips", "10.0.0.1 999.1.1.1 fe80::1"),
            "10.0.0.1\nfe80::1"
        );
        assert_eq!(run("extract-numbers", "a1 -3.5e2 and 42"), "-3.5e2\n42");
        assert_eq!(run("extract-hashtags", "#rust a#b #rust"), "#rust");
        assert_eq!(run("extract-mentions", "hi @ziggy, mail a@b.co"), "@ziggy");
        assert_eq!(
            run("extract-file-paths", "open src/main.rs and /etc/hosts now"),
            "src/main.rs\n/etc/hosts"
        );
        assert_eq!(run("extract-urls", "nothing here"), "");
    }

    #[test]
    fn copy_as_formats() {
        assert_eq!(run("copy-as-json", "a\"b\nc"), "\"a\\\"b\\nc\"");
        assert_eq!(run("copy-as-sql", "o'clock"), "'o''clock'");
        assert_eq!(run("copy-as-shell", "it's"), "'it'\\''s'");
        assert_eq!(run("copy-as-csv", "a\"b"), "\"a\"\"b\"");
        assert_eq!(run("copy-as-python", "it's"), "\"it's\"");
        assert_eq!(run("copy-as-go-raw", "a\\b"), "`a\\b`");
        assert_eq!(run("copy-as-rust-raw", "a\"b"), "r#\"a\"b\"#");
        assert_eq!(run("copy-as-markdown-block", "code"), "```\ncode\n```");
        assert_eq!(run("copy-as-blockquote", "a\nb"), "> a\n> b");
        assert_eq!(find("copy-as-json").unwrap().kind, TransformKind::Copy);
        assert_eq!(find("extract-urls").unwrap().kind, TransformKind::Extract);
    }
}
