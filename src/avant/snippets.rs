//! AV-47 — Snippet Engine (tabstops, defaults, mirrors, variables).
//!
//! The editor's own building blocks, owned by the user: a snippet
//! body with `$1` tabstops, `${1:default}` placeholders, mirrored
//! stops (the same index appearing twice edits together), `$0` as
//! the final resting place, and `$NAME` variables supplied by the
//! host (filename, date, clipboard…). Expansion returns the text
//! plus every tabstop's byte range, ordered for Tab-walking
//! (1, 2, …, then 0); `apply_tabstop_edit` rewrites all mirrors of a
//! stop at once. This is the VS Code snippet grammar's core,
//! implemented pure so any surface can drive it.
//!
//! This is **not** type-directed synthesis (AV-24): snippets are
//! fixed user text with holes; synthesis constructs programs.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Tabstop {
    /// VS Code numbering: 1-based stops, 0 = final cursor position.
    pub index: u32,
    /// Byte range in `Expansion::text`.
    pub start: usize,
    pub end: usize,
    pub placeholder: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExpandedSnippet {
    pub text: String,
    /// Tab-walk order: ascending index with 0 last, then by position.
    pub tabstops: Vec<Tabstop>,
}

/// Expand `body`. `variables` fills `$NAME` / `${NAME}` holes
/// (unknown variables expand to empty). `\$` is a literal dollar.
pub fn expand(body: &str, variables: &BTreeMap<String, String>) -> ExpandedSnippet {
    let mut text = String::with_capacity(body.len());
    let mut stops: Vec<Tabstop> = Vec::new();
    let bytes = body.as_bytes();
    let mut i = 0usize;
    while i < body.len() {
        let ch = body[i..].chars().next().unwrap();
        if ch == '\\' && i + 1 < body.len() && bytes[i + 1] == b'$' {
            text.push('$');
            i += 2;
            continue;
        }
        if ch != '$' {
            text.push(ch);
            i += ch.len_utf8();
            continue;
        }
        // '$' encountered.
        let rest = &body[i + 1..];
        if let Some(stripped) = rest.strip_prefix('{') {
            // ${...} form: tabstop, default, or variable.
            match stripped.find('}') {
                Some(close) => {
                    let inner = &stripped[..close];
                    expand_braced(inner, variables, &mut text, &mut stops);
                    i += 1 + 1 + close + 1;
                    continue;
                }
                None => {
                    text.push('$');
                    i += 1;
                    continue;
                }
            }
        }
        // $NAME / $123 bare forms.
        let name_len = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .map(|c| c.len_utf8())
            .sum::<usize>();
        if name_len == 0 {
            text.push('$');
            i += 1;
            continue;
        }
        let name = &rest[..name_len];
        if name.chars().all(|c| c.is_ascii_digit()) {
            let index: u32 = name.parse().unwrap_or(0);
            let start = text.len();
            stops.push(Tabstop {
                index,
                start,
                end: start,
                placeholder: String::new(),
            });
        } else if let Some(value) = variables.get(name) {
            text.push_str(value);
        }
        i += 1 + name_len;
    }
    // Stable sort by (is_zero, index, start): mirrors keep their
    // left-to-right order within one tabstop index.
    stops.sort_by_key(|stop| (stop.index == 0, stop.index, stop.start));
    ExpandedSnippet {
        text,
        tabstops: stops,
    }
}

fn expand_braced(
    inner: &str,
    variables: &BTreeMap<String, String>,
    text: &mut String,
    stops: &mut Vec<Tabstop>,
) {
    // ${1:default} tabstop with placeholder.
    if let Some(colon) = inner.find(':') {
        let (head, default) = (&inner[..colon], &inner[colon + 1..]);
        if !head.is_empty() && head.chars().all(|c| c.is_ascii_digit()) {
            let index: u32 = head.parse().unwrap_or(0);
            let start = text.len();
            text.push_str(default);
            stops.push(Tabstop {
                index,
                start,
                end: text.len(),
                placeholder: default.to_string(),
            });
            return;
        }
    }
    if inner.chars().all(|c| c.is_ascii_digit()) && !inner.is_empty() {
        let index: u32 = inner.parse().unwrap_or(0);
        let start = text.len();
        stops.push(Tabstop {
            index,
            start,
            end: start,
            placeholder: String::new(),
        });
        return;
    }
    // Variable form (unknown -> empty).
    if let Some(value) = variables.get(inner) {
        text.push_str(value);
    }
}

/// Replace every occurrence of tabstop `index` with `replacement`
/// (mirrors edit together), returning the new text.
pub fn apply_tabstop_edit(snippet: &ExpandedSnippet, index: u32, replacement: &str) -> String {
    let mut ranges: Vec<(usize, usize)> = snippet
        .tabstops
        .iter()
        .filter(|stop| stop.index == index)
        .map(|stop| (stop.start, stop.end))
        .collect();
    if ranges.is_empty() {
        return snippet.text.clone();
    }
    ranges.sort_by_key(|b| std::cmp::Reverse(b.0)); // right-to-left keeps offsets valid
    let mut text = snippet.text.clone();
    for (start, end) in ranges {
        text.replace_range(start..end, replacement);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_vars() -> BTreeMap<String, String> {
        BTreeMap::new()
    }

    #[test]
    fn bare_tabstops_expand_in_walk_order() {
        let expanded = expand("fn $1($2) {\n    $0\n}", &no_vars());
        assert_eq!(expanded.text, "fn () {\n    \n}");
        let walked: Vec<u32> = expanded.tabstops.iter().map(|t| t.index).collect();
        assert_eq!(walked, vec![1, 2, 0]);
    }

    #[test]
    fn defaults_become_placeholders() {
        let expanded = expand("fn ${1:main}() { $0 }", &no_vars());
        assert_eq!(expanded.text, "fn main() {  }");
        let stop = &expanded.tabstops[0];
        assert_eq!(stop.placeholder, "main");
        assert_eq!(&expanded.text[stop.start..stop.end], "main");
    }

    #[test]
    fn mirrors_edit_together() {
        let expanded = expand("$1 + $1 = $2", &no_vars());
        let edited = apply_tabstop_edit(&expanded, 1, "x");
        assert_eq!(edited, "x + x = ");
    }

    #[test]
    fn editing_a_default_replaces_its_range() {
        let expanded = expand("let ${1:value} = $2;", &no_vars());
        let edited = apply_tabstop_edit(&expanded, 1, "total");
        assert_eq!(edited, "let total = ;");
    }

    #[test]
    fn variables_fill_from_the_host_map() {
        let mut vars = BTreeMap::new();
        vars.insert("TM_FILENAME".to_string(), "main.rs".to_string());
        let expanded = expand("// $TM_FILENAME\ncode", &vars);
        assert_eq!(expanded.text, "// main.rs\ncode");
        // Unknown variables vanish rather than leaking syntax.
        assert_eq!(expand("x$NOPE y", &no_vars()).text, "x y");
    }

    #[test]
    fn escaped_dollar_is_literal() {
        assert_eq!(expand("cost \\$5", &no_vars()).text, "cost $5");
    }
}
