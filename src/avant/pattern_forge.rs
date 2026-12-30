//! AV-76 — Pattern-by-Example Forge.
//!
//! Sometimes the user has examples, not a regex: `ORD-123`, `ORD-456`.
//! This core forges a matcher from same-length examples — positions
//! where every example agrees stay literal, positions sharing a
//! character class (digit/letter/space/punct) generalise to that class,
//! and mixed positions become wildcards. Character-class tokens match
//! one-or-more, so `ORD-123`/`ORD-456` also forge-match `ORD-7` and
//! `ORD-99999` while rejecting `ORD-ABC` and `ORX-123`. Matching is a
//! small backtracking scan; templates are plain data a host can render
//! as a regex or a highlight.
//!
//! This is **not** type-directed synthesis (AV-24): that builds typed
//! programs from components; this induces one flat string pattern.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CharClass {
    Digit,
    Alpha,
    Space,
    Punct,
}

fn class_of(c: char) -> CharClass {
    if c.is_ascii_digit() {
        CharClass::Digit
    } else if c.is_alphabetic() {
        CharClass::Alpha
    } else if c.is_whitespace() {
        CharClass::Space
    } else {
        CharClass::Punct
    }
}

impl CharClass {
    fn matches(self, c: char) -> bool {
        class_of(c) == self
    }
    /// Widest run a class token may consume (bounded for backtracking).
    fn max_run(self) -> usize {
        match self {
            CharClass::Digit | CharClass::Alpha => 64,
            CharClass::Space | CharClass::Punct => 8,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatternToken {
    Literal(char),
    Class(CharClass),
    Any,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PatternTemplate {
    pub tokens: Vec<PatternToken>,
}

/// Forge a template from examples that all share one length. Returns
/// `None` for an empty set or ragged lengths (the forge refuses to
/// guess a variable-length alignment it cannot justify).
pub fn forge(examples: &[&str]) -> Option<PatternTemplate> {
    let first = examples.first()?;
    let len = first.chars().count();
    if examples.iter().any(|e| e.chars().count() != len) {
        return None;
    }
    let columns: Vec<Vec<char>> = (0..len)
        .map(|i| examples.iter().filter_map(|e| e.chars().nth(i)).collect())
        .collect();
    let mut tokens: Vec<PatternToken> = Vec::new();
    for column in &columns {
        let token = if column.iter().all(|c| *c == column[0]) {
            PatternToken::Literal(column[0])
        } else {
            let class = class_of(column[0]);
            if column.iter().all(|c| class_of(*c) == class) {
                PatternToken::Class(class)
            } else {
                PatternToken::Any
            }
        };
        // Collapse consecutive identical class tokens: one-or-more
        // matching does the rest, and variable-width runs forge-match.
        if matches!(token, PatternToken::Class(_)) && tokens.last() == Some(&token) {
            continue;
        }
        tokens.push(token);
    }
    Some(PatternTemplate { tokens })
}

fn matches_at(tokens: &[PatternToken], text: &[char], ti: usize, si: usize) -> bool {
    if ti == tokens.len() {
        return si == text.len();
    }
    match tokens[ti] {
        PatternToken::Literal(c) => {
            si < text.len() && text[si] == c && matches_at(tokens, text, ti + 1, si + 1)
        }
        PatternToken::Any => si < text.len() && matches_at(tokens, text, ti + 1, si + 1),
        PatternToken::Class(class) => {
            let mut end = si;
            while end < text.len()
                && end - si < class.max_run()
                && class.matches(text[end])
            {
                end += 1;
            }
            // One-or-more: try every run length, shortest first.
            (si + 1..=end).any(|next| matches_at(tokens, text, ti + 1, next))
        }
    }
}

/// Does `text` match the forged template?
pub fn matches(template: &PatternTemplate, text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    matches_at(&template.tokens, &chars, 0, 0)
}

/// Render the template as a regex-flavoured string for display.
pub fn describe(template: &PatternTemplate) -> String {
    let mut out = String::new();
    for token in &template.tokens {
        match token {
            PatternToken::Literal(c) => {
                if c.is_ascii_punctuation() {
                    out.push('\\');
                }
                out.push(*c);
            }
            PatternToken::Class(CharClass::Digit) => out.push_str("\\d+"),
            PatternToken::Class(CharClass::Alpha) => out.push_str("[A-Za-z]+"),
            PatternToken::Class(CharClass::Space) => out.push_str("\\s+"),
            PatternToken::Class(CharClass::Punct) => out.push_str("[^A-Za-z0-9\\s]+"),
            PatternToken::Any => out.push('.'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples_forge_a_numbered_prefix_pattern() {
        let template = forge(&["ORD-123", "ORD-456"]).unwrap();
        assert!(matches(&template, "ORD-123"));
        assert!(matches(&template, "ORD-99999"));
        assert!(matches(&template, "ORD-7"));
        assert!(!matches(&template, "ORD-ABC"));
        assert!(!matches(&template, "ORX-123"));
        assert_eq!(describe(&template), "ORD\\-\\d+");
    }

    #[test]
    fn mixed_positions_become_wildcards() {
        let template = forge(&["a1", "b2"]).unwrap();
        assert!(matches(&template, "z9"));
        // Class tokens are one-or-more, so wider class runs still match.
        assert!(matches(&template, "z99"));
        let letters = forge(&["cat", "dog"]).unwrap();
        assert!(matches(&letters, "emu"));
        assert!(!matches(&letters, "e5u"));
    }

    #[test]
    fn ragged_or_empty_example_sets_refuse_to_forge() {
        assert!(forge(&[]).is_none());
        assert!(forge(&["abc", "abcd"]).is_none());
        assert!(forge(&["only"]).is_some());
    }

    #[test]
    fn literal_agreement_stays_literal() {
        let template = forge(&["v1.2.3", "v1.2.9"]).unwrap();
        assert!(matches(&template, "v1.2.100"));
        assert!(!matches(&template, "v2.2.3"));
    }
}
