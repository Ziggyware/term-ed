//! Free helper functions (split from app.rs).

use super::*;

/// Recognize provider model IDs explicitly marked as free.
pub fn is_free_model(value: &str) -> bool {
    value.contains("free")
}


pub(super) fn byte_at(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

/// UE round 4 free helpers (UE-71..UE-80).

/// All matched bracket pairs in `chars` as (open, close) char indices,
/// via a stack; mismatched closers are ignored.
pub(super) fn bracket_pairs(chars: &[char]) -> Vec<(usize, usize)> {
    let mut stack: Vec<(char, usize)> = Vec::new();
    let mut pairs = Vec::new();
    for (i, c) in chars.iter().enumerate() {
        match c {
            '(' | '[' | '{' => stack.push((*c, i)),
            ')' | ']' | '}' => {
                let want = match c {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if let Some(pos) = stack.iter().rposition(|(o, _)| *o == want) {
                    let (_, open) = stack.remove(pos);
                    pairs.push((open, i));
                }
            }
            _ => {}
        }
    }
    pairs
}

/// UE-72: percent-encode everything outside the RFC 3986 unreserved set.
pub(super) fn url_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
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

/// UE-73: percent-decode (`+` = space, form-style); `None` on a bad
/// escape or non-UTF-8 result.
pub(super) fn url_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hi = char::from(*bytes.get(i + 1)?).to_digit(16)?;
                let lo = char::from(*bytes.get(i + 2)?).to_digit(16)?;
                out.push((hi * 16 + lo) as u8);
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
    String::from_utf8(out).ok()
}

/// UE-84: natural ordering — digit runs compare by value, so
/// `file2` sorts before `file10`; text compares case-insensitively
/// with the raw string as the tiebreak.
pub(super) fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (mut i2, mut j2) = (i, j);
            while i2 < a.len() && a[i2].is_ascii_digit() {
                i2 += 1;
            }
            while j2 < b.len() && b[j2].is_ascii_digit() {
                j2 += 1;
            }
            let na = &a[i..i2];
            let nb = &b[j..j2];
            let ta = &na[na.iter().take_while(|c| **c == b'0').count()..];
            let tb = &nb[nb.iter().take_while(|c| **c == b'0').count()..];
            match ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb)) {
                Ordering::Equal => {}
                ord => return ord,
            }
            i = i2;
            j = j2;
        } else {
            match a[i].to_ascii_lowercase().cmp(&b[j].to_ascii_lowercase()) {
                Ordering::Equal => {
                    i += 1;
                    j += 1;
                }
                ord => return ord,
            }
        }
    }
    (a.len() - i).cmp(&(b.len() - j)).then_with(|| a.cmp(b))
}

/// UE-85: pad the left-hand side of each `key = value` line so the
/// `=` signs line up at the widest left side. Lines without `=` (or
/// with `==`/`<=`/`>=`/`!=` as the first operator) are left alone.
pub(super) fn align_on_equals(lines: Vec<String>) -> Vec<String> {
    let split = |line: &str| -> Option<(String, String)> {
        let bytes = line.as_bytes();
        for i in 0..bytes.len() {
            if bytes[i] == b'=' {
                let prev_ok = i == 0 || !matches!(bytes[i - 1], b'=' | b'<' | b'>' | b'!');
                let next_ok = bytes.get(i + 1) != Some(&b'=');
                if prev_ok && next_ok {
                    return Some((
                        line[..i].trim_end().to_owned(),
                        line[i + 1..].trim_start().to_owned(),
                    ));
                }
                return None;
            }
        }
        None
    };
    let parts: Vec<Option<(String, String)>> = lines.iter().map(|l| split(l)).collect();
    let width = parts
        .iter()
        .filter_map(|p| p.as_ref().map(|(lhs, _)| lhs.chars().count()))
        .max()
        .unwrap_or(0);
    lines
        .into_iter()
        .zip(parts)
        .map(|(line, part)| match part {
            Some((lhs, rhs)) => {
                let pad = width - lhs.chars().count();
                if rhs.is_empty() {
                    format!("{lhs}{} =", " ".repeat(pad))
                } else {
                    format!("{lhs}{} = {rhs}", " ".repeat(pad))
                }
            }
            None => line,
        })
        .collect()
}

/// UE-96: whitespace-tolerant hex decode; `None` on odd length, a
/// non-hex digit, or a non-UTF-8 result.
pub(super) fn hex_decode(text: &str) -> Option<String> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if digits.is_empty() || digits.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(digits.len() / 2);
    for pair in digits.chunks_exact(2) {
        let hi = char::from(pair[0]).to_digit(16)?;
        let lo = char::from(pair[1]).to_digit(16)?;
        out.push((hi * 16 + lo) as u8);
    }
    String::from_utf8(out).ok()
}

/// UE-98: Fisher–Yates shuffle seeded from the clock and pid (same
/// entropy story as the UUID fallback — fine for shuffling lines).
pub(super) fn shuffle_lines(mut lines: Vec<String>) -> Vec<String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut state = nanos ^ (u64::from(std::process::id()) << 32) ^ 0x9E37_79B9_7F4A_7C15;
    if state == 0 {
        state = 0x2545_F491_4F6C_DD1D;
    }
    for i in (1..lines.len()).rev() {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        let j = (state.wrapping_mul(0x2545_F491_4F6C_DD1D) % (i as u64 + 1)) as usize;
        lines.swap(i, j);
    }
    lines
}

/// UE-101/108: pad the left-hand side of each line so the separator
/// `find` locates lines up at the widest left side. `find` returns the
/// separator's byte index; lines it rejects are left alone. Width is
/// counted in chars (as UE-85), so wide glyphs can still misalign.
pub(super) fn align_on_separator(
    lines: Vec<String>,
    sep: char,
    find: impl Fn(&str) -> Option<usize>,
) -> Vec<String> {
    let parts: Vec<Option<(String, String)>> = lines
        .iter()
        .map(|line| {
            find(line).map(|i| {
                (
                    line[..i].trim_end().to_owned(),
                    line[i + sep.len_utf8()..].trim_start().to_owned(),
                )
            })
        })
        .collect();
    let width = parts
        .iter()
        .filter_map(|p| p.as_ref().map(|(lhs, _)| lhs.chars().count()))
        .max()
        .unwrap_or(0);
    lines
        .into_iter()
        .zip(parts)
        .map(|(line, part)| match part {
            Some((lhs, rhs)) => {
                let pad = " ".repeat(width - lhs.chars().count());
                if rhs.is_empty() {
                    format!("{lhs}{pad}{sep}")
                } else {
                    format!("{lhs}{pad}{sep} {rhs}")
                }
            }
            None => line,
        })
        .collect()
}

/// UE-101: align on the first `:` that is not part of `::` (paths,
/// generics) or `://` (URLs). A line whose first colon is one of
/// those is still scanned for a later qualifying colon.
pub(super) fn align_on_colon(lines: Vec<String>) -> Vec<String> {
    align_on_separator(lines, ':', |line| {
        let bytes = line.as_bytes();
        (0..bytes.len()).find(|&i| {
            bytes[i] == b':'
                && bytes.get(i + 1) != Some(&b':')
                && (i == 0 || bytes[i - 1] != b':')
                && !(bytes.get(i + 1) == Some(&b'/') && bytes.get(i + 2) == Some(&b'/'))
        })
    })
}

/// UE-108: align on the first `,` (CSV rows, argument lists).
pub(super) fn align_on_comma(lines: Vec<String>) -> Vec<String> {
    align_on_separator(lines, ',', |line| line.find(','))
}

/// UE-109: sort lines (case-insensitive on the trimmed start, like
/// Sort Lines) and drop duplicates, keeping the first of each —
/// DedupeLines' key rules: trailing whitespace ignored, blank lines
/// always kept.
pub(super) fn sort_lines_unique(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_by_key(|l| l.trim_start().to_ascii_lowercase());
    let mut seen = std::collections::HashSet::new();
    lines.retain(|l| {
        let key = l.trim_end();
        key.trim().is_empty() || seen.insert(key.to_owned())
    });
    lines
}

/// UE-110: collapse each line's internal whitespace runs to one
/// space, preserving its leading indent exactly; trailing whitespace
/// goes, and an indent-only line becomes empty.
pub(super) fn collapse_whitespace_lines(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .map(|line| {
            let indent_len = line.len() - line.trim_start().len();
            let (indent, rest) = line.split_at(indent_len);
            let body = rest.split_whitespace().collect::<Vec<_>>().join(" ");
            if body.is_empty() {
                String::new()
            } else {
                format!("{indent}{body}")
            }
        })
        .collect()
}

/// UE-113: whitespace-tolerant binary decode (space-separated or
/// continuous whole bytes of 0/1); `None` on a partial byte, a
/// non-binary digit, or a non-UTF-8 result.
pub(super) fn binary_decode(text: &str) -> Option<String> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if digits.is_empty() || digits.len() % 8 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(digits.len() / 8);
    for byte in digits.chunks_exact(8) {
        let mut value = 0u8;
        for &bit in byte {
            value = (value << 1)
                | match bit {
                    b'0' => 0,
                    b'1' => 1,
                    _ => return None,
                };
        }
        out.push(value);
    }
    String::from_utf8(out).ok()
}

/// UE-114: ROT13 — letters rotate by 13 (its own inverse), everything
/// else passes through.
pub(super) fn rot13(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'a'..='z' => char::from(b'a' + (c as u8 - b'a' + 13) % 26),
            'A'..='Z' => char::from(b'A' + (c as u8 - b'A' + 13) % 26),
            _ => c,
        })
        .collect()
}

/// UE-115: sentence case — lowercase everything, then capitalise the
/// first letter and any letter starting a sentence after `.`/`!`/`?`
/// plus whitespace (so `3.14 value` does not capitalise).
pub(super) fn sentence_case(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cap_next = true;
    let mut after_terminator = false;
    for c in text.chars() {
        if cap_next && c.is_alphabetic() {
            out.extend(c.to_uppercase());
            cap_next = false;
            after_terminator = false;
        } else {
            out.extend(c.to_lowercase());
            if matches!(c, '.' | '!' | '?') {
                after_terminator = true;
            } else if after_terminator && c.is_whitespace() {
                cap_next = true;
                after_terminator = false;
            } else if !c.is_whitespace() {
                after_terminator = false;
            }
        }
    }
    out
}

/// UE-116: CONSTANT_CASE — snake_case's word splitting (UE round 1),
/// uppercased.
pub(super) fn constant_case(text: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for c in text.chars() {
        if c.is_alphanumeric() {
            if c.is_uppercase() && prev_lower && !out.ends_with('_') {
                out.push('_');
            }
            out.extend(c.to_uppercase());
            prev_lower = c.is_lowercase() || c.is_numeric();
        } else {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            prev_lower = false;
        }
    }
    out.trim_matches('_').to_owned()
}

/// UE-120: the innermost quote pair enclosing char column `col` on
/// one line, as (open, close) char indices. Quotes pair sequentially
/// per quote character; a quote preceded by `\` is skipped (a doubled
/// backslash before a quote is not distinguished).
pub(super) fn inside_quotes(line: &str, col: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = line.chars().collect();
    let mut best: Option<(usize, usize)> = None;
    for quote in ['"', '\'', '`'] {
        let mut open: Option<usize> = None;
        for (i, &c) in chars.iter().enumerate() {
            if c != quote || (i > 0 && chars[i - 1] == '\\') {
                continue;
            }
            match open.take() {
                None => open = Some(i),
                Some(start) => {
                    let encloses = (start < col && col <= i) || col == start || col == i + 1;
                    if encloses && i > start + 1 && best.is_none_or(|(b, e)| i - start < e - b) {
                        best = Some((start, i));
                    }
                }
            }
        }
    }
    best
}

/// UE-121: align on the first `|` that is not part of `||` and has
/// non-blank text before it (so a Markdown table row's leading `|`
/// is skipped in favour of the next cell separator).
pub(super) fn align_on_pipe(lines: Vec<String>) -> Vec<String> {
    align_on_separator(lines, '|', |line| {
        let bytes = line.as_bytes();
        (0..bytes.len()).find(|&i| {
            bytes[i] == b'|'
                && bytes.get(i + 1) != Some(&b'|')
                && (i == 0 || bytes[i - 1] != b'|')
                && !line[..i].trim().is_empty()
        })
    })
}

/// UE-125: slugify — lowercase, alphanumeric runs kept, every other
/// run collapses to one `-`, no leading/trailing `-`. Unlike
/// kebab-case (UE-24) camelCase humps are not split.
pub(super) fn slugify(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_owned()
}

/// UE-126: escape the five HTML-significant characters.
pub(super) fn html_escape(text: &str) -> String {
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

/// UE-127: decode HTML entities. Every `&` must open a well-formed
/// `&name;` / `&#123;` / `&#x1F600;` entity from the known set below;
/// anything else is `None` so the buffer stays untouched.
pub(super) fn html_unescape(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let end = tail.find(';')?;
        let entity = &tail[..end];
        if entity.is_empty() || entity.len() > 10 {
            return None;
        }
        let decoded = if let Some(num) = entity.strip_prefix('#') {
            let value = if let Some(hex) = num.strip_prefix(['x', 'X']) {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                num.parse::<u32>().ok()?
            };
            if value == 0 {
                return None;
            }
            char::from_u32(value)?
        } else {
            match entity {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                "copy" => '\u{a9}',
                "reg" => '\u{ae}',
                "trade" => '\u{2122}',
                "hellip" => '\u{2026}',
                "mdash" => '\u{2014}',
                "ndash" => '\u{2013}',
                "lsquo" => '\u{2018}',
                "rsquo" => '\u{2019}',
                "ldquo" => '\u{201c}',
                "rdquo" => '\u{201d}',
                "laquo" => '\u{ab}',
                "raquo" => '\u{bb}',
                "times" => '\u{d7}',
                "divide" => '\u{f7}',
                "plusmn" => '\u{b1}',
                "deg" => '\u{b0}',
                "micro" => '\u{b5}',
                "para" => '\u{b6}',
                "middot" => '\u{b7}',
                "bull" => '\u{2022}',
                "euro" => '\u{20ac}',
                "pound" => '\u{a3}',
                "yen" => '\u{a5}',
                "cent" => '\u{a2}',
                "sect" => '\u{a7}',
                "dagger" => '\u{2020}',
                "permil" => '\u{2030}',
                "larr" => '\u{2190}',
                "uarr" => '\u{2191}',
                "rarr" => '\u{2192}',
                "darr" => '\u{2193}',
                "harr" => '\u{2194}',
                "minus" => '\u{2212}',
                "infin" => '\u{221e}',
                "ne" => '\u{2260}',
                "le" => '\u{2264}',
                "ge" => '\u{2265}',
                _ => return None,
            }
        };
        out.push(decoded);
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// UE-131..UE-133 word splitting: non-alphanumeric separators and
/// camelCase humps (including acronym ends, `HTTPServer` ->
/// `HTTP`, `Server`) delimit words; words come back as written.
pub(super) fn split_case_words(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut words = Vec::new();
    let mut cur = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            continue;
        }
        let prev = cur.chars().last();
        let boundary = match prev {
            Some(p) if c.is_uppercase() && (p.is_lowercase() || p.is_numeric()) => true,
            Some(p) if c.is_uppercase() && p.is_uppercase() => {
                chars.get(i + 1).is_some_and(|n| n.is_lowercase())
            }
            _ => false,
        };
        if boundary {
            words.push(std::mem::take(&mut cur));
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// UE-131: Train-Case — each word capitalised, joined with `-`.
pub(super) fn train_case(text: &str) -> String {
    split_case_words(text)
        .iter()
        .map(|w| {
            let mut cs = w.chars();
            match cs.next() {
                Some(first) => {
                    first.to_uppercase().collect::<String>() + &cs.as_str().to_lowercase()
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// UE-132: dot.case — lowercase words joined with `.`.
pub(super) fn dot_case(text: &str) -> String {
    split_case_words(text)
        .iter()
        .map(|w| w.to_lowercase())
        .collect::<Vec<_>>()
        .join(".")
}

/// UE-133: path/case — lowercase words joined with `/`.
pub(super) fn path_case(text: &str) -> String {
    split_case_words(text)
        .iter()
        .map(|w| w.to_lowercase())
        .collect::<Vec<_>>()
        .join("/")
}

/// UE-134: aLtErNaTiNg CaSe — letters alternate lower/upper,
/// starting lowercase; non-letters pass through without flipping.
pub(super) fn alternating_case(text: &str) -> String {
    let mut upper = false;
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_alphabetic() {
            if upper {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
            upper = !upper;
        } else {
            out.push(c);
        }
    }
    out
}

/// UE-136: split each line on commas into trimmed lines (the
/// inverse of Join Lines, UE-06). Quoted commas are not honoured;
/// empty parts are dropped, comma-free lines pass through.
pub(super) fn split_lines_on_comma(lines: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for line in lines {
        if line.contains(',') {
            out.extend(
                line.split(',')
                    .map(|p| p.trim().to_owned())
                    .filter(|p| !p.is_empty()),
            );
        } else {
            out.push(line);
        }
    }
    out
}

/// UE-137: flip a boolean-ish word, preserving its casing style;
/// anything else comes back unchanged (a no-op toast upstream).
pub(super) fn toggle_boolean(text: &str) -> String {
    match text {
        "true" => "false",
        "false" => "true",
        "True" => "False",
        "False" => "True",
        "TRUE" => "FALSE",
        "FALSE" => "TRUE",
        "yes" => "no",
        "no" => "yes",
        "Yes" => "No",
        "No" => "Yes",
        "YES" => "NO",
        "NO" => "YES",
        "on" => "off",
        "off" => "on",
        "On" => "Off",
        "Off" => "On",
        "ON" => "OFF",
        "OFF" => "ON",
        _ => return text.to_owned(),
    }
    .to_owned()
}

/// UE-138: prefix lines with `1. `, `2. `, ... (every line,
/// blanks included, so numbering matches line position).
pub(super) fn number_lines(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .enumerate()
        .map(|(i, l)| format!("{}. {l}", i + 1))
        .collect()
}

/// UE-139: Markdown blockquote toggle — prefix `> ` (bare `>` on
/// blank lines), or strip it when every non-blank line has it.
pub(super) fn quote_lines_markdown(lines: Vec<String>) -> Vec<String> {
    let quoted = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .all(|l| l.starts_with("> ") || l.as_str() == ">");
    if quoted && lines.iter().any(|l| !l.trim().is_empty()) {
        lines
            .into_iter()
            .map(|l| {
                l.strip_prefix("> ")
                    .or_else(|| l.strip_prefix('>'))
                    .unwrap_or(&l)
                    .to_owned()
            })
            .collect()
    } else {
        lines
            .into_iter()
            .map(|l| {
                if l.trim().is_empty() {
                    ">".to_owned()
                } else {
                    format!("> {l}")
                }
            })
            .collect()
    }
}

/// UE-141: align on the first `;` (CSS/declaration lists).
pub(super) fn align_on_semicolon(lines: Vec<String>) -> Vec<String> {
    align_on_separator(lines, ';', |line| line.find(';'))
}

/// UE-142: a strict JSON string literal for `text`.

/// UE-161: sort by word count ascending (stable).
pub(super) fn sort_lines_by_word_count(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_by_key(|l| l.split_whitespace().count());
    lines
}

/// UE-162: SQL string literal (single quotes doubled).
pub(super) fn sql_string(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// UE-163: POSIX shell single-quoting (`'\''` for embedded quotes).
pub(super) fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// UE-172: lines as CSV fields (RFC 4180 quoting when needed).
pub(super) fn csv_row(text: &str) -> String {
    text.lines()
        .map(|field| {
            if field.contains([',', '"', '\n']) {
                format!("\"{}\"", field.replace('"', "\"\""))
            } else {
                field.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// UE-167/179/180: toggle a multi-char wrap around the text.
pub(super) fn wrap_str(text: &str, open: &str, close: &str) -> String {
    if text.len() >= open.len() + close.len() && text.starts_with(open) && text.ends_with(close) {
        text[open.len()..text.len() - close.len()].to_owned()
    } else {
        format!("{open}{text}{close}")
    }
}

/// UE-168: toggle `- [ ] ` checkboxes; existing `- ` items gain the
/// box, checked/unchecked boxes are stripped when all lines have one.
pub(super) fn markdown_checkbox_lines(lines: Vec<String>) -> Vec<String> {
    let has_box = |l: &str| {
        let t = l.trim_start();
        t.starts_with("- [ ] ") || t.starts_with("- [x] ") || t.starts_with("- [X] ")
    };
    let all_boxed = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .all(|l| has_box(l))
        && lines.iter().any(|l| !l.trim().is_empty());
    lines
        .into_iter()
        .map(|l| {
            if l.trim().is_empty() {
                return l;
            }
            let indent = l.len() - l.trim_start().len();
            let (head, tail) = l.split_at(indent);
            if all_boxed {
                format!("{head}{}", &tail[6..])
            } else if has_box(&l) {
                l
            } else if let Some(rest) = tail.strip_prefix("- ") {
                format!("{head}- [ ] {rest}")
            } else {
                format!("{head}- [ ] {tail}")
            }
        })
        .collect()
}

/// UE-169: URLs (http/https/www) in order, punctuation trimmed.
pub(super) fn extract_urls(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|tok| {
            tok.trim_start_matches(['(', '<', '"', '\'', '['])
                .trim_end_matches([')', '>', '"', '\'', ']', '.', ',', ';', ':', '!', '?'])
        })
        .filter(|tok| {
            tok.starts_with("http://") || tok.starts_with("https://") || tok.starts_with("www.")
        })
        .map(str::to_owned)
        .collect()
}

/// UE-170: email addresses in order (shape-checked, mailto: stripped).
pub(super) fn extract_emails(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|tok| {
            tok.trim_start_matches(['(', '<', '"', '\'', '['])
                .trim_end_matches([')', '>', '"', '\'', ']', '.', ',', ';', ':', '!', '?'])
                .strip_prefix("mailto:")
                .unwrap_or_else(|| {
                    tok.trim_start_matches(['(', '<', '"', '\'', '['])
                        .trim_end_matches([')', '>', '"', '\'', ']', '.', ',', ';', ':', '!', '?'])
                })
        })
        .filter(|tok| match tok.split_once('@') {
            Some((local, domain)) => {
                !local.is_empty()
                    && domain.contains('.')
                    && !domain.starts_with('.')
                    && !domain.ends_with('.')
                    && tok.matches('@').count() == 1
            }
            None => false,
        })
        .map(str::to_owned)
        .collect()
}

/// UE-173: pad lines on the left so each is centred in the widest.
pub(super) fn center_lines(lines: Vec<String>) -> Vec<String> {
    let width = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
    lines
        .into_iter()
        .map(|l| {
            let trimmed = l.trim();
            let pad = width.saturating_sub(trimmed.chars().count()) / 2;
            format!("{}{trimmed}", " ".repeat(pad))
        })
        .collect()
}

/// UE-174: word-wrap lines at 80 columns, indent preserved; a single
/// word longer than the width stays whole.
pub(super) fn hard_wrap_lines_80(lines: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for line in lines {
        let indent_len = line.len() - line.trim_start().len();
        let indent = &line[..indent_len];
        let mut current = String::new();
        for word in line.split_whitespace() {
            if current.is_empty() {
                current = format!("{indent}{word}");
            } else if current.chars().count() + 1 + word.chars().count() <= 80 {
                current.push(' ');
                current.push_str(word);
            } else {
                out.push(std::mem::take(&mut current));
                current = format!("{indent}{word}");
            }
        }
        out.push(if current.is_empty() { line } else { current });
    }
    out
}

/// UE-175: join consecutive non-blank lines into paragraphs (the
/// inverse of hard wrap); blank lines separate paragraphs.
pub(super) fn unwrap_paragraphs(lines: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut para: Vec<String> = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            if !para.is_empty() {
                out.push(para.join(" "));
                para.clear();
            }
            out.push(line);
        } else {
            para.push(line.trim().to_owned());
        }
    }
    if !para.is_empty() {
        out.push(para.join(" "));
    }
    out
}

/// UE-176: sort by the first number in each line; numberless lines
/// keep their relative order at the end.
pub(super) fn sort_lines_by_numeric_value(mut lines: Vec<String>) -> Vec<String> {
    pub(in crate::app) fn first_number(line: &str) -> Option<f64> {
        let bytes: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < bytes.len() {
            let start = i;
            if bytes[i] == '-' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                i += 1;
            }
            if i < bytes.len() && bytes[i].is_ascii_digit() {
                while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == '.') {
                    i += 1;
                }
                let s: String = bytes[start..i].iter().collect();
                if let Ok(v) = s.trim_end_matches('.').parse::<f64>() {
                    return Some(v);
                }
            }
            i = start + 1;
        }
        None
    }
    lines.sort_by(|a, b| match (first_number(a), first_number(b)) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    lines
}

/// UE-177: uppercase the first alphabetic char of each line.
pub(super) fn capitalize_lines(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .map(|l| {
            let mut done = false;
            l.chars()
                .map(|c| {
                    if !done && c.is_alphabetic() {
                        done = true;
                        c.to_uppercase().collect::<String>()
                    } else {
                        c.to_string()
                    }
                })
                .collect()
        })
        .collect()
}

/// UE-178: add `;` to lines lacking it, or strip it when all have it.
pub(super) fn toggle_trailing_semicolon_lines(lines: Vec<String>) -> Vec<String> {
    toggle_trailing_char_lines(lines, ';')
}

pub(super) fn toggle_trailing_char_lines(lines: Vec<String>, ch: char) -> Vec<String> {
    let all = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .all(|l| l.trim_end().ends_with(ch))
        && lines.iter().any(|l| !l.trim().is_empty());
    lines
        .into_iter()
        .map(|l| {
            if l.trim().is_empty() {
                l
            } else if all {
                l.trim_end().trim_end_matches(ch).to_owned()
            } else if l.trim_end().ends_with(ch) {
                l
            } else {
                format!("{}{ch}", l.trim_end())
            }
        })
        .collect()
}

/// UE-181: TOML basic string (escapes incl. \uXXXX for controls/DEL).
pub(super) fn toml_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\u{:04X}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// UE-182: YAML single-quoted string (quotes doubled; newlines are
/// kept literal, which YAML folds to spaces on read).
pub(super) fn yaml_string(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// UE-185: renumber `1.` / `2)` list items sequentially per indent
/// level; non-list lines pass through and do not reset a level.
pub(super) fn renumber_ordered_list(lines: Vec<String>) -> Vec<String> {
    let mut counters: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    lines
        .into_iter()
        .map(|l| {
            let indent = l.len() - l.trim_start().len();
            let rest = &l[indent..];
            let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
            if digits == 0 {
                return l;
            }
            let after = &rest[digits..];
            if !(after.starts_with(". ") || after.starts_with(") ")) {
                return l;
            }
            let n = counters.entry(indent).or_insert(0);
            *n += 1;
            format!("{}{}{}", &l[..indent], n, after)
        })
        .collect()
}

/// UE-186: sort by leading-indent depth (tab counts 4), stable.
pub(super) fn sort_lines_by_indent(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_by_key(|l| {
        l.chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum::<usize>()
    });
    lines
}

/// UE-187: `#rgb`/`#rgba`/`#rrggbb`/`#rrggbbaa` colours in order;
/// a longer hex run is not a colour and is skipped whole.
pub(super) fn extract_hex_colors(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '#' {
            let start = i + 1;
            let mut j = start;
            while j < chars.len() && chars[j].is_ascii_hexdigit() {
                j += 1;
            }
            if matches!(j - start, 3 | 4 | 6 | 8) {
                out.push(chars[i..j].iter().collect());
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    out
}

/// UE-188: dotted-quad IPv4 addresses, each octet validated 0-255.
pub(super) fn extract_ip_addresses(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let tok: String = chars[start..i].iter().collect();
            let tok = tok.trim_end_matches('.');
            let parts: Vec<&str> = tok.split('.').collect();
            if parts.len() == 4
                && parts.iter().all(|p| {
                    !p.is_empty() && p.len() <= 3 && p.parse::<u16>().is_ok_and(|v| v <= 255)
                })
            {
                out.push(tok.to_owned());
            }
        } else {
            i += 1;
        }
    }
    out
}

/// UE-192: trailing-comma toggle (UE-178's rule, comma).
pub(super) fn toggle_trailing_comma_lines(lines: Vec<String>) -> Vec<String> {
    toggle_trailing_char_lines(lines, ',')
}

/// UE-193: cycle heading level none -> # -> ... -> ###### -> none,
/// per line, indent preserved.
pub(super) fn cycle_markdown_heading_lines(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .map(|l| {
            if l.trim().is_empty() {
                return l;
            }
            let indent = l.len() - l.trim_start().len();
            let (head, rest) = l.split_at(indent);
            let hashes = rest.chars().take_while(|c| *c == '#').count();
            if hashes > 0 && hashes <= 6 && rest[hashes..].starts_with(' ') {
                if hashes == 6 {
                    format!("{head}{}", &rest[7..])
                } else {
                    format!("{head}{} {}", "#".repeat(hashes + 1), &rest[hashes + 1..])
                }
            } else {
                format!("{head}# {rest}")
            }
        })
        .collect()
}

/// UE-194: numbers (optional sign, one decimal point) in order.
pub(super) fn extract_numbers(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let signed = chars[i] == '-'
            && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit())
            && (i == 0 || !chars[i - 1].is_ascii_digit());
        if chars[i].is_ascii_digit() || signed {
            let start = i;
            if signed {
                i += 1;
            }
            let mut dot = false;
            while i < chars.len() && (chars[i].is_ascii_digit() || (chars[i] == '.' && !dot)) {
                dot |= chars[i] == '.';
                i += 1;
            }
            let tok: String = chars[start..i].iter().collect();
            out.push(tok.trim_end_matches('.').to_owned());
        } else {
            i += 1;
        }
    }
    out
}

/// UE-195: escape regex metacharacters for a literal search.
pub(super) fn regex_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// UE-196: undo regex escaping (`\n`/`\t`/`\r` become the control
/// chars, `\` + punctuation becomes the punctuation, anything else
/// keeps both characters).
pub(super) fn regex_unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            None => out.push('\\'),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(p) if p.is_ascii_punctuation() => out.push(p),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    out
}

/// UE-197: sort by file extension (after the last dot of the last
/// path segment, case-insensitive); extensionless lines first.
pub(super) fn sort_lines_by_extension(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_by_key(|l| {
        let name = l.trim().rsplit(['/', '\\']).next().unwrap_or("");
        match name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() => ext.to_ascii_lowercase(),
            _ => String::new(),
        }
    });
    lines
}

/// UE-241: Python string literal (double-quoted; `\xXX` for other
/// control chars/DEL, non-ASCII kept as Python 3 source text).
pub(super) fn python_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{07}' => out.push_str("\\a"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\u{0b}' => out.push_str("\\v"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// UE-242: Rust raw string; the hash count is one more than the
/// longest run of `#` following a `"` in the text, so the closing
/// delimiter can never occur inside the literal.
pub(super) fn rust_raw_string(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut hashes = 1usize;
    for (i, c) in chars.iter().enumerate() {
        if *c == '"' {
            let run = chars[i + 1..].iter().take_while(|h| **h == '#').count();
            hashes = hashes.max(run + 1);
        }
    }
    let fence = "#".repeat(hashes);
    format!("r{fence}\"{text}\"{fence}")
}

/// UE-244: canonical 8-4-4-4-12 hex UUIDs in order, case preserved;
/// a longer hex/hyphen run around a candidate rejects it.
pub(super) fn extract_uuids(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let groups = [8usize, 4, 4, 4, 12];
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        // `id-<uuid>` counts; a hex digit (or hex + `-`) glued to the
        // front means this is a fragment of a longer run.
        let boundary = i == 0
            || !(chars[i - 1].is_ascii_hexdigit()
                || (chars[i - 1] == '-' && i >= 2 && chars[i - 2].is_ascii_hexdigit()));
        if boundary && chars[i].is_ascii_hexdigit() {
            let mut pos = i;
            let mut ok = true;
            for (g, len) in groups.iter().enumerate() {
                if g > 0 {
                    if chars.get(pos) != Some(&'-') {
                        ok = false;
                        break;
                    }
                    pos += 1;
                }
                if pos + len > chars.len()
                    || !chars[pos..pos + len].iter().all(|c| c.is_ascii_hexdigit())
                {
                    ok = false;
                    break;
                }
                pos += len;
            }
            let tail_ok = match chars.get(pos) {
                None => true,
                Some(c) if c.is_ascii_hexdigit() => false,
                Some(c) if *c == '-' => !chars.get(pos + 1).is_some_and(|c| c.is_ascii_hexdigit()),
                Some(_) => true,
            };
            if ok && tail_ok {
                out.push(chars[i..pos].iter().collect());
                i = pos;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// UE-245: semver `X.Y.Z` (optional `v` prefix, prerelease and build
/// metadata) in order. Core components reject leading zeroes; a
/// fourth dotted component (IP address, file name) rejects the match.
pub(super) fn extract_semver_versions(text: &str) -> Vec<String> {
    pub(in crate::app) fn parse_at(chars: &[char], start: usize) -> Option<usize> {
        let mut pos = start;
        if chars.get(pos) == Some(&'v') {
            pos += 1;
        }
        for part in 0..3 {
            if part > 0 {
                if chars.get(pos) != Some(&'.') {
                    return None;
                }
                pos += 1;
            }
            let begin = pos;
            while chars.get(pos).is_some_and(|c| c.is_ascii_digit()) {
                pos += 1;
            }
            if pos == begin || (pos - begin > 1 && chars[begin] == '0') {
                return None;
            }
        }
        // A fourth component means this is not a version.
        if chars.get(pos) == Some(&'.')
            && chars
                .get(pos + 1)
                .is_some_and(|c| c.is_ascii_alphanumeric())
        {
            return None;
        }
        for marker in ['-', '+'] {
            if chars.get(pos) == Some(&marker) {
                let mut scan = pos + 1;
                let mut valid = true;
                loop {
                    let begin = scan;
                    while chars
                        .get(scan)
                        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '-')
                    {
                        scan += 1;
                    }
                    if scan == begin {
                        valid = false;
                        break;
                    }
                    if chars.get(scan) == Some(&'.') {
                        scan += 1;
                    } else {
                        break;
                    }
                }
                if valid {
                    pos = scan;
                }
            }
        }
        if chars
            .get(pos)
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
        {
            return None;
        }
        Some(pos)
    }

    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let starts = chars[i].is_ascii_digit()
            || (chars[i] == 'v' && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit()));
        // `release-1.2.3` counts; a letter/digit/dot glued to the
        // front means this is a fragment of something longer.
        let boundary = i == 0 || !(chars[i - 1].is_ascii_alphanumeric() || chars[i - 1] == '.');
        if starts && boundary {
            if let Some(end) = parse_at(&chars, i) {
                out.push(chars[i..end].iter().collect());
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// UE-246: sort by first-word length (chars), stable; blank lines first.
pub(super) fn sort_lines_by_first_word_length(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_by_key(|l| {
        l.split_whitespace()
            .next()
            .map(|w| w.chars().count())
            .unwrap_or(0)
    });
    lines
}

/// UE-248: trailing-colon toggle (UE-178's rule, colon).
pub(super) fn toggle_trailing_colon_lines(lines: Vec<String>) -> Vec<String> {
    toggle_trailing_char_lines(lines, ':')
}

/// UE-250: path-like tokens in order: rooted, `~/`, `./`, `../`,
/// drive-letter and UNC paths always count; a bare relative path
/// needs a file extension or at least two separators, so prose like
/// `and/or` is skipped. URLs are excluded, `file://` is unwrapped,
/// and a `:line:col` suffix is kept.
pub(super) fn extract_file_paths(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for tok in text.split_whitespace() {
        let tok = tok.rsplit('=').next().unwrap_or(tok);
        let tok = tok
            .trim_start_matches(['(', '<', '"', '\'', '[', '{', '`'])
            .trim_end_matches([')', '>', '"', '\'', ']', '}', '`', ',', ';', '!', '?']);
        let tok = tok.strip_prefix("file://").unwrap_or(tok);
        let tok = tok.trim_end_matches(['.', ':']);
        if !(tok.contains('/') || tok.contains('\\')) || tok.contains("://") {
            continue;
        }
        if !tok.chars().all(|c| {
            c.is_alphanumeric()
                || matches!(
                    c,
                    '/' | '\\' | '.' | '_' | '-' | '~' | '@' | '+' | '%' | ':'
                )
        }) {
            continue;
        }
        let drive = tok.len() >= 3
            && tok.as_bytes()[0].is_ascii_alphabetic()
            && tok.as_bytes()[1] == b':'
            && matches!(tok.as_bytes()[2], b'/' | b'\\');
        let rooted = tok.starts_with('/')
            || tok.starts_with("~/")
            || tok.starts_with("./")
            || tok.starts_with("../")
            || tok.starts_with("\\\\")
            || drive;
        let segments: Vec<&str> = tok.split(['/', '\\']).collect();
        let inner_empty =
            segments.iter().skip(1).any(|s| s.is_empty()) && !tok.ends_with(['/', '\\']);
        if inner_empty {
            continue;
        }
        let last = segments.last().copied().unwrap_or("");
        let last = last.split(':').next().unwrap_or("");
        let has_extension = match last.rsplit_once('.') {
            Some((stem, ext)) => !stem.is_empty() && !ext.is_empty(),
            None => false,
        };
        if rooted || has_extension || segments.len() >= 3 {
            out.push(tok.to_owned());
        }
    }
    out
}

/// UE-251: C string literal (double-quoted; three-digit octal for
/// other control chars/DEL so a following digit cannot merge into
/// the escape, non-ASCII kept as source text).
pub(super) fn c_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{07}' => out.push_str("\\a"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\u{0b}' => out.push_str("\\v"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\{:03o}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// UE-252: Go raw string (backtick-quoted). Partial: Go raw strings
/// cannot contain a backtick and strip carriage returns, so text
/// with either falls back to an interpreted double-quoted literal.
pub(super) fn go_raw_string(text: &str) -> String {
    if !text.contains('`') && !text.contains('\r') {
        return format!("`{text}`");
    }
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// UE-254: trailing-period toggle (UE-178's rule, period).
pub(super) fn toggle_trailing_period_lines(lines: Vec<String>) -> Vec<String> {
    toggle_trailing_char_lines(lines, '.')
}

/// UE-255: `#hashtags` in order (`#` + letter/underscore + word
/// chars); a `#` glued to a word or another `#` does not start one.
pub(super) fn extract_hashtags(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let boundary = i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '#');
        if chars[i] == '#'
            && boundary
            && chars
                .get(i + 1)
                .is_some_and(|c| c.is_alphabetic() || *c == '_')
        {
            let mut pos = i + 1;
            while chars
                .get(pos)
                .is_some_and(|c| c.is_alphanumeric() || *c == '_')
            {
                pos += 1;
            }
            out.push(chars[i..pos].iter().collect());
            i = pos;
        } else {
            i += 1;
        }
    }
    out
}

/// UE-256: `@mentions` in order; the `@` in an email address is
/// glued to the local part, so emails are not extracted.
pub(super) fn extract_mentions(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let boundary =
            i == 0 || !(chars[i - 1].is_alphanumeric() || matches!(chars[i - 1], '@' | '.' | '_'));
        if chars[i] == '@'
            && boundary
            && chars
                .get(i + 1)
                .is_some_and(|c| c.is_alphanumeric() || *c == '_')
        {
            let mut pos = i + 1;
            while chars
                .get(pos)
                .is_some_and(|c| c.is_alphanumeric() || matches!(*c, '_' | '-'))
            {
                pos += 1;
            }
            while pos > i + 1 && chars[pos - 1] == '-' {
                pos -= 1;
            }
            out.push(chars[i..pos].iter().collect());
            i = pos;
        } else {
            i += 1;
        }
    }
    out
}

/// UE-258: sort by last-word length (chars), stable; blank lines first.
pub(super) fn sort_lines_by_last_word_length(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_by_key(|l| {
        l.split_whitespace()
            .last()
            .map(|w| w.chars().count())
            .unwrap_or(0)
    });
    lines
}

pub(super) fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// UE-143: `text` as an HTML blockquote; trailing newline dropped.
pub(super) fn html_blockquote(text: &str) -> String {
    let body = text.trim_end_matches('\n');
    let inner = body
        .lines()
        .map(html_escape)
        .collect::<Vec<_>>()
        .join("<br>\n");
    format!("<blockquote>\n{inner}\n</blockquote>\n")
}

/// UE-146: drop HTML tags (and comments), keeping the text between
/// them. A `<` with no closing `>` is kept literally; entities are
/// left for HTML Unescape (UE-127).
pub(super) fn strip_html_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if let Some(end) = tail.find("-->") {
            if tail.starts_with("<!--") {
                rest = &tail[end + 3..];
                continue;
            }
        }
        match tail.find('>') {
            Some(end) => rest = &tail[end + 1..],
            None => {
                out.push_str(tail);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// UE-147: words sorted case-insensitively, rejoined with one space
/// (the selection's own line breaks are not preserved).
pub(super) fn sort_words(text: &str) -> String {
    let mut words: Vec<&str> = text.split_whitespace().collect();
    words.sort_by_key(|w| w.to_ascii_lowercase());
    words.join(" ")
}

/// UE-148: words in reverse order, rejoined with one space.
pub(super) fn reverse_words(text: &str) -> String {
    text.split_whitespace().rev().collect::<Vec<_>>().join(" ")
}

/// UE-149: first occurrence of each word kept (case-sensitive),
/// rejoined with one space.
pub(super) fn dedupe_words(text: &str) -> String {
    let mut seen = std::collections::HashSet::new();
    text.split_whitespace()
        .filter(|w| seen.insert(*w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// UE-154: Markdown list toggle — prefix `- ` on non-blank lines, or
/// strip it when every non-blank line has it (UE-139's rule).
pub(super) fn markdown_list_lines(lines: Vec<String>) -> Vec<String> {
    let listed = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .all(|l| l.trim_start().starts_with("- "));
    if listed && lines.iter().any(|l| !l.trim().is_empty()) {
        lines
            .into_iter()
            .map(|l| {
                let indent = l.len() - l.trim_start().len();
                let (head, tail) = l.split_at(indent);
                match tail.strip_prefix("- ") {
                    Some(rest) => format!("{head}{rest}"),
                    None => l,
                }
            })
            .collect()
    } else {
        lines
            .into_iter()
            .map(|l| {
                if l.trim().is_empty() {
                    l
                } else {
                    format!("- {l}")
                }
            })
            .collect()
    }
}

/// UE-155: sort by each line's last word (case-insensitive), so
/// surname-style lists order by the trailing token.
pub(super) fn sort_lines_by_last_word(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_by_key(|l| {
        l.split_whitespace()
            .last()
            .unwrap_or("")
            .to_ascii_lowercase()
    });
    lines
}

/// UE-156: split each line on semicolons into trimmed lines (the
/// UE-136 comma analogue; quoted semicolons are not honoured).
pub(super) fn split_lines_on_semicolon(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .flat_map(|l| {
            l.split(';')
                .map(|p| p.trim().to_owned())
                .filter(|p| !p.is_empty())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// UE-157: escape every non-ASCII or control char as \uXXXX
/// (surrogate pairs past the BMP); printable ASCII passes through.
pub(super) fn unicode_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if (' '..='~').contains(&c) {
            out.push(c);
        } else {
            let mut buf = [0u16; 2];
            for unit in c.encode_utf16(&mut buf) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

/// UE-158: decode \uXXXX escapes. Every `\u` must be well-formed and
/// surrogates must pair up, else None and the buffer is untouched.
/// Other backslashes pass through literally.
pub(super) fn unicode_unescape(text: &str) -> Option<String> {
    pub(in crate::app) fn hex4(chars: &[char]) -> Option<u16> {
        if chars.len() < 4 {
            return None;
        }
        let mut v: u32 = 0;
        for c in &chars[..4] {
            v = v * 16 + c.to_digit(16)?;
        }
        Some(v as u16)
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' && chars.get(i + 1) == Some(&'u') {
            let unit = hex4(&chars[i + 2..])?;
            i += 6;
            if (0xD800..0xDC00).contains(&unit) {
                // High surrogate: a \uDC00..\uDFFF must follow.
                if chars.get(i) != Some(&'\\') || chars.get(i + 1) != Some(&'u') {
                    return None;
                }
                let low = hex4(&chars[i + 2..])?;
                if !(0xDC00..0xE000).contains(&low) {
                    return None;
                }
                i += 6;
                let cp = 0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                out.push(char::from_u32(cp)?);
            } else if (0xDC00..0xE000).contains(&unit) {
                return None; // lone low surrogate
            } else {
                out.push(char::from_u32(u32::from(unit))?);
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    Some(out)
}

/// UE-159: strip a leading `1. ` / `2) ` number from each line (the
/// inverse of Number Lines, UE-138; indented numbers keep indent).
pub(super) fn remove_line_numbers(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .map(|l| {
            let indent = l.len() - l.trim_start().len();
            let (head, tail) = l.split_at(indent);
            let digits = tail.chars().take_while(|c| c.is_ascii_digit()).count();
            if digits == 0 {
                return l;
            }
            let rest = &tail[digits..];
            match rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
                Some(rest) => format!("{head}{rest}"),
                None => l,
            }
        })
        .collect()
}

/// UE-79: unix seconds as ISO-8601 UTC (`YYYY-MM-DDTHH:MM:SSZ`), via
/// the civil-from-days algorithm — no chrono dependency.
pub(super) fn format_unix_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let tod = secs % 86_400;
    let (hh, mm, ss) = (tod / 3600, (tod % 3600) / 60, tod % 60);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

pub(super) fn utc_timestamp_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_unix_utc(secs)
}

/// UE-80: a version-4 UUID. Entropy from `/dev/urandom` where present;
/// elsewhere a xorshift seeded from time, pid and a counter (unique,
/// not cryptographic — labelled as such in the ledger).
pub(super) fn new_uuid_v4() -> String {
    let mut bytes = [0u8; 16];
    let filled = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| {
            use std::io::Read as _;
            f.read_exact(&mut bytes)
        })
        .is_ok();
    if !filled {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let mut state = nanos
            ^ (u64::from(std::process::id()) << 32)
            ^ COUNTER.fetch_add(0x9E37_79B9_7F4A_7C15, std::sync::atomic::Ordering::Relaxed);
        if state == 0 {
            state = 0x2545_F491_4F6C_DD1D;
        }
        for chunk in bytes.chunks_mut(8) {
            // xorshift64*
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            let v = state.wrapping_mul(0x2545_F491_4F6C_DD1D);
            chunk.copy_from_slice(&v.to_le_bytes()[..chunk.len()]);
        }
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40; // version 4
    bytes[8] = (bytes[8] & 0x3f) | 0x80; // RFC 4122 variant
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
}

/// The real git dir for `root` or any parent: `.git` directory, or the
/// `gitdir:` file a worktree/submodule leaves behind. Shared by the
/// branch, HEAD-hash and remote lookups so they cannot drift.
pub(super) fn git_dir_for(root: &Path) -> Option<PathBuf> {
    let mut dir = Some(root);
    while let Some(d) = dir {
        let dot = d.join(".git");
        if dot.is_dir() {
            return Some(dot);
        }
        if dot.is_file()
            && let Ok(s) = std::fs::read_to_string(&dot)
            && let Some(p) = s.trim().strip_prefix("gitdir:")
        {
            let p = Path::new(p.trim());
            return Some(if p.is_absolute() {
                p.to_path_buf()
            } else {
                d.join(p)
            });
        }
        dir = d.parent();
    }
    None
}

/// UE-58: full HEAD commit hash, read straight from `.git` (loose ref,
/// packed-refs, detached HEAD, worktrees) — no git subprocess.
pub(super) fn git_head_hash(root: &Path) -> Option<String> {
    let git_dir = git_dir_for(root)?;
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    let is_hash = |s: &str| s.len() >= 7 && s.chars().all(|c| c.is_ascii_hexdigit());
    if is_hash(head) {
        return Some(head.to_owned());
    }
    let refname = head.strip_prefix("ref:")?.trim();
    if let Ok(s) = std::fs::read_to_string(git_dir.join(refname)) {
        let s = s.trim();
        if is_hash(s) {
            return Some(s.to_owned());
        }
    }
    // Packed refs live in the common dir; for a plain repo that is the
    // git dir itself. Worktrees name it in `commondir`.
    let common = std::fs::read_to_string(git_dir.join("commondir"))
        .map(|s| {
            let p = Path::new(s.trim());
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                git_dir.join(p)
            }
        })
        .unwrap_or_else(|_| git_dir.clone());
    let packed = std::fs::read_to_string(common.join("packed-refs")).ok()?;
    for line in packed.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.starts_with('^') {
            continue;
        }
        if let Some((hash, name)) = line.split_once(' ')
            && name.trim() == refname
            && is_hash(hash.trim())
        {
            return Some(hash.trim().to_owned());
        }
    }
    None
}

pub(super) fn git_branch(root: &Path) -> Option<String> {
    let git_dir = git_dir_for(root)?;
    let s = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let s = s.trim();
    Some(match s.strip_prefix("ref: refs/heads/") {
        Some(b) => b.to_string(),
        None => s.chars().take(8).collect(),
    })
}

/// UE-76: the `origin` remote URL (first remote when there is no
/// origin), parsed from `.git/config` — no git subprocess. Worktrees
/// keep config in the common dir.
pub(super) fn git_remote_url(root: &Path) -> Option<String> {
    let git_dir = git_dir_for(root)?;
    let common = std::fs::read_to_string(git_dir.join("commondir"))
        .map(|s| {
            let p = Path::new(s.trim());
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                git_dir.join(p)
            }
        })
        .unwrap_or_else(|_| git_dir.clone());
    let config = std::fs::read_to_string(common.join("config"))
        .or_else(|_| std::fs::read_to_string(git_dir.join("config")))
        .ok()?;
    let mut section = String::new();
    let mut first: Option<String> = None;
    for line in config.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line.to_owned();
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && key.trim() == "url"
            && section.starts_with("[remote")
        {
            let url = value.trim().to_owned();
            if section.contains("\"origin\"") {
                return Some(url);
            }
            first.get_or_insert(url);
        }
    }
    first
}


pub(super) fn dir_size(path: &Path, depth: usize) -> u64 {
    if depth == 0 {
        return 0;
    }
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => meta.len(),
        Ok(_) => std::fs::read_dir(path)
            .map(|read| read.flatten().map(|e| dir_size(&e.path(), depth - 1)).sum())
            .unwrap_or(0),
        Err(_) => 0,
    }
}

/// Human error text: what happened, without raw debug/serde dumps.
pub fn human_error(error: &anyhow::Error) -> String {
    let text = format!("{error:#}");
    let first = text.lines().next().unwrap_or("Something went wrong");
    if first.len() > 180 {
        format!(
            "{}…",
            &first[..first
                .char_indices()
                .nth(180)
                .map(|(i, _)| i)
                .unwrap_or(first.len())]
        )
    } else {
        first.to_string()
    }
}


pub(super) fn unique_dest(dir: &Path, name: &std::ffi::OsStr) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let stem = Path::new(name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string_lossy().into_owned());
    let ext = Path::new(name)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    for n in 1..1000 {
        let cand = if n == 1 {
            dir.join(format!("{stem} copy{ext}"))
        } else {
            dir.join(format!("{stem} copy {n}{ext}"))
        };
        if !cand.exists() {
            return cand;
        }
    }
    first
}

pub(super) fn copy_recursive(src: &Path, dest: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        // Copy the target's contents, never follow into a link loop.
        let target = std::fs::read_link(src)?;
        let resolved = if target.is_absolute() {
            target
        } else {
            src.parent().unwrap_or(Path::new(".")).join(target)
        };
        return copy_recursive(&resolved, dest);
    }
    if meta.is_dir() {
        std::fs::create_dir_all(dest)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &dest.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(src, dest).map(|_| ())
    }
}

pub(super) fn remove_recursive(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

