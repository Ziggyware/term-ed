use super::*;

/// Compact symbol map of a source file: declaration lines only,
/// so a large file can be navigated for a fraction of its cost.
pub(super) fn outline_lines(text: &str) -> String {
    const PREFIXES: [&str; 16] = [
        "pub fn ",
        "pub async fn ",
        "pub(crate) fn ",
        "fn ",
        "async fn ",
        "struct ",
        "pub struct ",
        "enum ",
        "pub enum ",
        "trait ",
        "impl ",
        "class ",
        "def ",
        "func ",
        "function ",
        "const ",
    ];
    let mut out: Vec<String> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let t = line.trim_start();
        if PREFIXES.iter().any(|p| t.starts_with(p)) {
            let shown: String = t.chars().take(120).collect();
            out.push(format!("{}: {shown}", n + 1));
            if out.len() >= 300 {
                out.push("… (outline truncated; read a line range)".into());
                break;
            }
        }
    }
    if out.is_empty() {
        "(no declarations found)".to_string()
    } else {
        out.join("\n")
    }
}

/// Replace the unique run of lines equal to `old` modulo trailing
/// whitespace, preserving the file's line-ending style. Returns
/// None when the run is absent or ambiguous, so callers fail closed.
pub(super) fn fuzzy_replace_once(text: &str, old: &str, new: &str, crlf: bool) -> Option<String> {
    let old_lines: Vec<&str> = old.lines().collect();
    if old_lines.is_empty() {
        return None;
    }
    let file_lines: Vec<&str> = text.lines().collect();
    let mut found: Option<usize> = None;
    if file_lines.len() >= old_lines.len() {
        for start in 0..=(file_lines.len() - old_lines.len()) {
            let matches = old_lines
                .iter()
                .zip(&file_lines[start..start + old_lines.len()])
                .all(|(o, f)| o.trim_end() == f.trim_end());
            if matches {
                if found.is_some() {
                    return None;
                }
                found = Some(start);
            }
        }
    }
    let start = found?;
    let eol = if crlf { "\r\n" } else { "\n" };
    let mut out: Vec<&str> = Vec::with_capacity(file_lines.len() + new.lines().count());
    out.extend_from_slice(&file_lines[..start]);
    out.extend(new.lines());
    out.extend_from_slice(&file_lines[start + old_lines.len()..]);
    let mut joined = out.join(eol);
    if text.ends_with('\n') {
        joined.push_str(eol);
    }
    Some(joined)
}

/// Read a text file, decoding UTF-8/UTF-16 (with or without BOM). The
/// detected encoding is returned so callers can re-encode on write and keep
/// the file in its original encoding.
pub(super) fn read_text(
    path: &std::path::Path,
) -> Result<(crate::text_encoding::TextEncoding, String), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    crate::text_encoding::decode(&bytes).map_err(|e| format!("cannot read {}: {e}", path.display()))
}
