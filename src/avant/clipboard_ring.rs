//! AV-46 — Smart Clipboard Ring (typed history + paste transforms).
//!
//! The system clipboard holds exactly one thing; users copy thirty.
//! This ring sits above `crate::clipboard`'s single register: every
//! copy is classified (code / path / URL / numbers / text),
//! deduplicated by trimmed content with move-to-front on re-copy,
//! and capped. At paste time, `paste_candidate` picks by context —
//! pasting into a `.rs` buffer prefers the code clip, into notes the
//! text one — and `transform` reshapes a clip (trim, sort lines,
//! dedupe lines, reverse lines) before it lands.
//!
//! This complements rather than replaces the clipboard register:
//! the ring is the user's history and intent layer, the register is
//! the OS transport.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipKind {
    Code,
    Path,
    Url,
    Numbers,
    Text,
}

impl ClipKind {
    pub fn label(self) -> &'static str {
        match self {
            ClipKind::Code => "code",
            ClipKind::Path => "path",
            ClipKind::Url => "url",
            ClipKind::Numbers => "numbers",
            ClipKind::Text => "text",
        }
    }
}

const CODE_HINTS: &[&str] = &[
    "fn ", "pub ", "let ", "return", "if ", "for ", "while ", "import ", "class ",
    "#include", "=>", "->", "{}", "()", ";", "=",
];

const KNOWN_EXTENSIONS: &[&str] = &[
    ".rs", ".py", ".js", ".ts", ".c", ".h", ".cpp", ".go", ".java", ".md", ".txt",
    ".json", ".toml", ".yaml", ".yml", ".sh",
];

/// Classify a clip by shape. Order matters: URL and path win over
/// code (paths contain slashes and dots), numbers over text.
pub fn classify(text: &str) -> ClipKind {
    let trimmed = text.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") || trimmed.starts_with("www.") {
        return ClipKind::Url;
    }
    let looks_like_path = !trimmed.contains(char::is_whitespace)
        && trimmed.contains('/')
        && (trimmed.starts_with("~/")
            || trimmed.starts_with('/')
            || trimmed.starts_with("./")
            || trimmed.starts_with("../")
            || KNOWN_EXTENSIONS
                .iter()
                .any(|ext| trimmed.to_ascii_lowercase().ends_with(ext)));
    if looks_like_path {
        return ClipKind::Path;
    }
    let numeric = !trimmed.is_empty()
        && trimmed
            .split_whitespace()
            .all(|tok| tok.parse::<f64>().is_ok());
    if numeric {
        return ClipKind::Numbers;
    }
    if CODE_HINTS.iter().any(|hint| trimmed.contains(hint)) {
        return ClipKind::Code;
    }
    ClipKind::Text
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transform {
    Trim,
    SortLines,
    DedupLines,
    ReverseLines,
}

pub fn transform(text: &str, how: Transform) -> String {
    match how {
        Transform::Trim => text.trim().to_string(),
        Transform::SortLines => {
            let mut lines: Vec<&str> = text.lines().collect();
            lines.sort();
            lines.join("\n")
        }
        Transform::DedupLines => {
            let mut seen: Vec<&str> = Vec::new();
            for line in text.lines() {
                if !seen.contains(&line) {
                    seen.push(line);
                }
            }
            seen.join("\n")
        }
        Transform::ReverseLines => text.lines().rev().collect::<Vec<_>>().join("\n"),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub text: String,
    pub kind: ClipKind,
    pub tick: u64,
}

#[derive(Clone, Debug)]
pub struct ClipboardRing {
    capacity: usize,
    clips: Vec<Clip>, // most recent first
}

impl ClipboardRing {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            clips: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.clips.len()
    }

    pub fn is_empty(&self) -> bool {
        self.clips.is_empty()
    }

    pub fn entries(&self) -> &[Clip] {
        &self.clips
    }

    /// Push a copy. Re-copying identical trimmed content moves the
    /// existing clip to the front (returns `false`); a genuinely new
    /// clip returns `true`. Evicts beyond capacity from the tail.
    pub fn push(&mut self, text: String, tick: u64) -> bool {
        let key = text.trim().to_string();
        if let Some(position) = self.clips.iter().position(|c| c.text.trim() == key) {
            let mut clip = self.clips.remove(position);
            clip.tick = tick;
            self.clips.insert(0, clip);
            return false;
        }
        let kind = classify(&text);
        self.clips.insert(
            0,
            Clip {
                text,
                kind,
                tick,
            },
        );
        self.clips.truncate(self.capacity);
        true
    }

    pub fn clear(&mut self) {
        self.clips.clear();
    }

    /// Best paste candidate for a target file extension: code clips
    /// for code files, text for prose, paths/urls anywhere — most
    /// recent first within the preferred kind, else the freshest clip.
    pub fn paste_candidate(&self, target_extension: &str) -> Option<&Clip> {
        let ext = target_extension.trim_start_matches('.').to_ascii_lowercase();
        let preferred = match ext.as_str() {
            "rs" | "py" | "js" | "ts" | "c" | "h" | "cpp" | "go" | "java" | "sh" | "toml"
            | "json" | "yaml" | "yml" => Some(ClipKind::Code),
            "md" | "txt" | "text" => Some(ClipKind::Text),
            _ => None,
        };
        if let Some(kind) = preferred {
            if let Some(clip) = self.clips.iter().find(|c| c.kind == kind) {
                return Some(clip);
            }
        }
        self.clips.first()
    }
}

impl Default for ClipboardRing {
    fn default() -> Self {
        Self::new(50)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_classified_by_shape() {
        assert_eq!(classify("https://example.com/docs"), ClipKind::Url);
        assert_eq!(classify("src/main.rs"), ClipKind::Path);
        assert_eq!(classify("~/notes/todo.md"), ClipKind::Path);
        assert_eq!(classify("42 3.5 -7"), ClipKind::Numbers);
        assert_eq!(classify("fn main() { let x = 1; }"), ClipKind::Code);
        assert_eq!(classify("just some prose here"), ClipKind::Text);
    }

    #[test]
    fn recopies_move_to_front_instead_of_duplicating() {
        let mut ring = ClipboardRing::new(3);
        assert!(ring.push("alpha".into(), 1));
        assert!(ring.push("beta".into(), 2));
        assert!(!ring.push(" alpha ".into(), 3));
        assert_eq!(ring.len(), 2);
        assert_eq!(ring.entries()[0].text.trim(), "alpha");
        assert_eq!(ring.entries()[0].tick, 3);
    }

    #[test]
    fn capacity_evicts_oldest() {
        let mut ring = ClipboardRing::new(2);
        ring.push("one".into(), 1);
        ring.push("two".into(), 2);
        ring.push("three".into(), 3);
        assert_eq!(ring.len(), 2);
        assert_eq!(ring.entries()[1].text, "two");
    }

    #[test]
    fn transforms_reshape_lines() {
        assert_eq!(transform("  x  ", Transform::Trim), "x");
        assert_eq!(transform("b\na\nc", Transform::SortLines), "a\nb\nc");
        assert_eq!(transform("a\nb\na", Transform::DedupLines), "a\nb");
        assert_eq!(transform("a\nb\nc", Transform::ReverseLines), "c\nb\na");
    }

    #[test]
    fn paste_candidate_prefers_matching_kind() {
        let mut ring = ClipboardRing::new(10);
        ring.push("plain note".into(), 1);
        ring.push("fn go() {}".into(), 2);
        let code = ring.paste_candidate("rs").unwrap();
        assert_eq!(code.kind, ClipKind::Code);
        let prose = ring.paste_candidate("md").unwrap();
        assert_eq!(prose.kind, ClipKind::Text);
        // Unknown extension: freshest clip overall.
        assert_eq!(ring.paste_candidate("xyz").unwrap().kind, ClipKind::Code);
    }
}
