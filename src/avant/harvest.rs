//! AV-60 — Context Link Harvester (jump targets hiding in plain text).
//!
//! Logs, chat transcripts, docs and error dumps are full of things
//! worth opening: URLs, `src/main.rs:42:5` references, bare paths,
//! email addresses. Harvesting them by eye is slow and error-prone.
//! This scanner tokenises text, classifies each token (URL,
//! file:line reference, path, email), deduplicates by target with
//! an occurrence count, and orders the yield by frequency — the
//! jump targets a human actually needs first. Locations point back
//! at the first occurrence so every harvest entry is one click from
//! its context.
//!
//! This is **not** the wiki-link graph (AV-49, `[[links]]` between
//! the user's own notes) and not clickable-error plumbing: it
//! extracts references from arbitrary text the user is reading.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LinkKind {
    Url,
    FileLine,
    Path,
    Email,
}

impl LinkKind {
    pub fn label(self) -> &'static str {
        match self {
            LinkKind::Url => "url",
            LinkKind::FileLine => "file:line",
            LinkKind::Path => "path",
            LinkKind::Email => "email",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HarvestedLink {
    pub target: String,
    pub kind: LinkKind,
    /// 1-based line/column (in characters) of the first occurrence.
    pub line: usize,
    pub column: usize,
    pub occurrences: usize,
    /// Parsed line number for `FileLine` targets.
    pub target_line: Option<u32>,
    /// Parsed column number for `FileLine` targets, when present.
    pub target_column: Option<u32>,
}

const KNOWN_EXTENSIONS: &[&str] = &[
    ".rs", ".py", ".js", ".ts", ".tsx", ".jsx", ".c", ".h", ".cpp", ".hpp", ".go",
    ".java", ".rb", ".php", ".md", ".txt", ".json", ".toml", ".yaml", ".yml", ".sh",
    ".css", ".html", ".xml", ".csv", ".log",
];

fn is_delimiter(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '|'
        )
}

fn trim_token(token: &str) -> &str {
    let mut start = 0;
    for (idx, c) in token.char_indices() {
        if matches!(c, '"' | '\'' | '`' | '(' | '[' | '{' | '<') {
            start = idx + c.len_utf8();
        } else {
            break;
        }
    }
    let mut end = token.len();
    while end > start {
        let c = token[..end].chars().last().unwrap();
        if matches!(c, '"' | '\'' | '`' | ')' | ']' | '}' | '>' | '.' | ',' | ';' | ':' | '!' | '?') {
            end -= c.len_utf8();
        } else {
            break;
        }
    }
    &token[start..end]
}

fn has_known_extension(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    KNOWN_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
}

/// Detect `path:line[:col]` shapes. Returns (path, line, column).
fn parse_file_line(token: &str) -> Option<(String, u32, Option<u32>)> {
    // Find the first ':' whose remainder starts with digits and
    // whose prefix looks like a file path.
    let bytes: Vec<usize> = token.char_indices().map(|(i, _)| i).collect();
    let mut positions: Vec<usize> = bytes;
    positions.push(token.len());
    for window in positions.windows(2) {
        let idx = window[0];
        if token[idx..].starts_with(':') {
            let path = &token[..idx];
            let rest = &token[idx + 1..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() {
                continue;
            }
            // Windows drive letters ("C:\...") and URLs were handled
            // earlier; a file:line path needs a dot or a separator.
            if !(path.contains('.') || path.contains('/') || path.contains('\\')) {
                continue;
            }
            if !has_known_extension(path) && !path.contains('/') && !path.contains('\\') {
                continue;
            }
            let line: u32 = digits.parse().ok()?;
            let after = &rest[digits.len()..];
            let column = after
                .strip_prefix(':')
                .and_then(|tail| {
                    let col_digits: String =
                        tail.chars().take_while(|c| c.is_ascii_digit()).collect();
                    if col_digits.is_empty() || col_digits.len() != tail.len() {
                        None
                    } else {
                        col_digits.parse::<u32>().ok()
                    }
                });
            return Some((path.to_string(), line, column));
        }
    }
    None
}

fn looks_like_email(token: &str) -> bool {
    let parts: Vec<&str> = token.split('@').collect();
    if parts.len() != 2 {
        return false;
    }
    let (local, domain) = (parts[0], parts[1]);
    !local.is_empty()
        && domain.contains('.')
        && domain
            .rsplit('.')
            .next()
            .map(|tld| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()))
            .unwrap_or(false)
        && !domain.starts_with('.')
        && !domain.ends_with('.')
}

fn looks_like_path(token: &str) -> bool {
    if token.contains(char::is_whitespace) {
        return false;
    }
    let windows_drive = token.len() >= 3
        && token.as_bytes()[0].is_ascii_alphabetic()
        && &token[1..3] == ":\\";
    token.contains('\\') && windows_drive
        || token.starts_with("~/")
        || token.starts_with('/')
        || token.starts_with("./")
        || token.starts_with("../")
        || (token.contains('/') && has_known_extension(token))
        || (!token.contains('/') && has_known_extension(token) && token.contains('.'))
}

/// Scan `text` and return deduplicated jump targets, most frequent
/// first (ties broken by first occurrence).
pub fn harvest(text: &str) -> Vec<HarvestedLink> {
    let mut found: Vec<HarvestedLink> = Vec::new();
    for (line_index, line) in text.lines().enumerate() {
        let line_no = line_index + 1;
        let mut token_start: Option<usize> = None; // char index
        let mut chars: Vec<(usize, char)> = line.char_indices().collect();
        chars.push((line.len(), '\0'));
        for (char_pos, (byte_idx, ch)) in chars.iter().enumerate() {
            let boundary = *ch == '\0' || is_delimiter(*ch);
            if boundary {
                if let Some(start_char) = token_start.take() {
                    let start_byte = line
                        .char_indices()
                        .nth(start_char)
                        .map(|(b, _)| b)
                        .unwrap_or(line.len());
                    let token = trim_token(&line[start_byte..*byte_idx]);
                    if !token.is_empty() {
                        record(&mut found, token, line_no, start_char + 1);
                    }
                }
            } else if token_start.is_none() {
                token_start = Some(char_pos);
            }
        }
    }
    found.sort_by(|a, b| {
        b.occurrences
            .cmp(&a.occurrences)
            .then_with(|| a.line.cmp(&b.line))
            .then_with(|| a.column.cmp(&b.column))
            .then_with(|| a.target.cmp(&b.target))
    });
    found
}

fn record(found: &mut Vec<HarvestedLink>, token: &str, line: usize, column: usize) {
    let lower = token.to_ascii_lowercase();
    let (target, kind, target_line, target_column) =
        if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("www.") {
            (token.to_string(), LinkKind::Url, None, None)
        } else if let Some((path, line_no, col_no)) = parse_file_line(token) {
            (path, LinkKind::FileLine, Some(line_no), col_no)
        } else if looks_like_email(token) {
            (token.to_string(), LinkKind::Email, None, None)
        } else if looks_like_path(token) {
            (token.to_string(), LinkKind::Path, None, None)
        } else {
            return;
        };
    if let Some(existing) = found.iter_mut().find(|entry| {
        entry.kind == kind
            && entry.target == target
            && entry.target_line == target_line
            && entry.target_column == target_column
    }) {
        existing.occurrences += 1;
        return;
    }
    found.push(HarvestedLink {
        target,
        kind,
        line,
        column,
        occurrences: 1,
        target_line,
        target_column,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harvests_urls_file_lines_paths_and_emails() {
        let text = "\
see https://example.com/docs for details.
error at src/main.rs:42:5 and again src/main.rs:42:5!
mail ana@example.com, or open ~/notes/todo.md.
bare drivers.rs is also a path.";
        let found = harvest(text);
        let by_target: std::collections::BTreeMap<&str, &HarvestedLink> = found
            .iter()
            .map(|link| (link.target.as_str(), link))
            .collect();
        assert_eq!(by_target["https://example.com/docs"].kind, LinkKind::Url);
        let file_line = by_target["src/main.rs"];
        assert_eq!(file_line.kind, LinkKind::FileLine);
        assert_eq!(file_line.target_line, Some(42));
        assert_eq!(file_line.target_column, Some(5));
        assert_eq!(file_line.occurrences, 2);
        assert_eq!(by_target["ana@example.com"].kind, LinkKind::Email);
        assert_eq!(by_target["~/notes/todo.md"].kind, LinkKind::Path);
        assert_eq!(by_target["drivers.rs"].kind, LinkKind::Path);
    }

    #[test]
    fn frequency_orders_the_yield() {
        let text = "src/a.rs:1 src/b.rs:2 src/a.rs:1 src/a.rs:1";
        let found = harvest(text);
        assert_eq!(found[0].target, "src/a.rs");
        assert_eq!(found[0].occurrences, 3);
        assert_eq!(found[1].target, "src/b.rs");
    }

    #[test]
    fn punctuation_and_quotes_do_not_pollute_targets() {
        let text = "(\"https://x.dev/a\"), then 'src/main.rs:9'.";
        let found = harvest(text);
        let targets: Vec<&str> = found.iter().map(|l| l.target.as_str()).collect();
        assert!(targets.contains(&"https://x.dev/a"), "{targets:?}");
        assert!(targets.contains(&"src/main.rs"), "{targets:?}");
    }

    #[test]
    fn plain_prose_yields_nothing() {
        assert!(harvest("just some ordinary words here.").is_empty());
        assert!(harvest("").is_empty());
    }

    #[test]
    fn windows_paths_are_recognised() {
        let found = harvest(r"open C:\code\main.rs please");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].target, r"C:\code\main.rs");
        assert_eq!(found[0].kind, LinkKind::Path);
    }
}
