//! AV-44 — Reading Lens (emphasis + spacing profiles, opt-in).
//!
//! A rendering profile for text-heavy surfaces (comments, docs,
//! agent reports): emphasise a configurable fraction of each word's
//! leading characters with `**markers**` (the host's renderer bolds
//! them), and optionally insert blank lines at a configurable cadence
//! so dense paragraphs gain air. Honest framing matters: controlled
//! studies through 2026 find no reliable speed or comprehension gain
//! of word-beginning emphasis for skilled readers, and evidence for
//! dyslexic readers remains unproven
//! [2](https://phys.org/news/2026-09-bionic-faster-scientists.html)
//! [1](https://www.helperbird.com/explained/bionic-reading/) — but
//! some readers rate emphasised text most readable, and spacing
//! preferences are legitimately individual. The lens is therefore a
//! *preference* surface, never a medical claim: the user turns it on,
//! tunes it, and the editor applies it locally.
//!
//! This is **not** the skeleton reader (AV-13, which chooses *which*
//! symbols to show): the lens changes how shown text is rendered.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReadingProfile {
    /// Fraction of each word's characters to emphasise, 0.0..=1.0.
    pub emphasis_ratio: f32,
    /// Insert a blank line after every N lines (0 = off).
    pub blank_every: usize,
}

impl Default for ReadingProfile {
    fn default() -> Self {
        Self {
            emphasis_ratio: 0.4,
            blank_every: 0,
        }
    }
}

impl ReadingProfile {
    pub fn new(emphasis_ratio: f32, blank_every: usize) -> Self {
        Self {
            emphasis_ratio: emphasis_ratio.clamp(0.0, 1.0),
            blank_every,
        }
    }

    pub fn off() -> Self {
        Self {
            emphasis_ratio: 0.0,
            blank_every: 0,
        }
    }

    pub fn is_off(&self) -> bool {
        self.emphasis_ratio <= 0.0 && self.blank_every == 0
    }

    pub fn apply(&self, text: &str) -> String {
        let emphasised = if self.emphasis_ratio > 0.0 {
            apply_emphasis(text, self.emphasis_ratio)
        } else {
            text.to_string()
        };
        spaced_lines(&emphasised, self.blank_every)
    }
}

/// Wrap the leading `ceil(len × ratio)` characters of `word` in
/// `**…**`. Ratio 0 leaves the word untouched; ratio ≥ 1 wraps it all.
pub fn emphasize_word(word: &str, ratio: f32) -> String {
    let ratio = ratio.clamp(0.0, 1.0);
    if ratio <= 0.0 || word.is_empty() {
        return word.to_string();
    }
    let char_count = word.chars().count();
    let take = ((char_count as f32 * ratio).ceil() as usize).clamp(1, char_count);
    let split_at = word
        .char_indices()
        .nth(take)
        .map(|(idx, _)| idx)
        .unwrap_or(word.len());
    format!("**{}**{}", &word[..split_at], &word[split_at..])
}

/// Apply emphasis to every whitespace-delimited word, preserving all
/// whitespace (including newlines) exactly.
pub fn apply_emphasis(text: &str, ratio: f32) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    for chunk in text.split_inclusive(|c: char| c.is_whitespace()) {
        let split_at = chunk
            .find(|c: char| c.is_whitespace())
            .unwrap_or(chunk.len());
        let (word, trailing) = chunk.split_at(split_at);
        out.push_str(&emphasize_word(word, ratio));
        out.push_str(trailing);
    }
    out
}

/// Insert a blank line after every `every` lines (0 = unchanged).
/// No trailing blank is added after the final line.
pub fn spaced_lines(text: &str, every: usize) -> String {
    if every == 0 {
        return text.to_string();
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let line_count = lines.len();
    let mut out: Vec<String> = Vec::with_capacity(line_count + line_count / every);
    for (index, line) in lines.into_iter().enumerate() {
        out.push(line.to_string());
        let is_last = index + 1 == line_count;
        if !is_last && (index + 1) % every == 0 {
            out.push(String::new());
        }
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emphasis_wraps_the_leading_fraction() {
        assert_eq!(emphasize_word("reading", 0.5), "**read**ing");
        assert_eq!(emphasize_word("reading", 0.0), "reading");
        assert_eq!(emphasize_word("go", 1.0), "**go**");
        assert_eq!(emphasize_word("a", 0.4), "**a**");
    }

    #[test]
    fn apply_preserves_whitespace_and_newlines() {
        let text = "hello world\nsecond line here";
        let out = apply_emphasis(text, 0.5);
        assert_eq!(out, "**hel**lo **wor**ld\n**sec**ond **li**ne **he**re");
    }

    #[test]
    fn spacing_inserts_blank_lines_without_trailing_one() {
        let out = spaced_lines("a\nb\nc\nd", 2);
        assert_eq!(out, "a\nb\n\nc\nd");
        assert_eq!(spaced_lines("a\nb", 0), "a\nb");
    }

    #[test]
    fn profile_off_is_identity() {
        let text = "plain text\nunchanged";
        assert_eq!(ReadingProfile::off().apply(text), text);
        assert!(ReadingProfile::off().is_off());
        let on = ReadingProfile::new(0.5, 1).apply(text);
        assert!(on.contains("**pla**in") && on.contains("\n\n"));
    }
}
