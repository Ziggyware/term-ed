//! AV-71 — Living Glossary Miner.
//!
//! Every codebase speaks a private dialect — `SessionToken`,
//! `session_tokens`, `sessions-token` — that no dictionary knows. This
//! core mines identifier and prose terms, splits camelCase/snake/kebab,
//! singularises naively, and folds variants into canonical glossary
//! entries with frequencies, observed forms, and a few verbatim context
//! lines each. The host renders the glossary; the miner only counts.
//!
//! This is **not** the wiki-link graph (AV-49): that wires notes the
//! user linked by hand; this discovers terms nobody linked yet.

use std::collections::BTreeMap;

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "for", "from", "in", "is",
    "it", "of", "on", "or", "that", "the", "this", "to", "with",
];

/// Split one identifier-ish token into lowercase parts: snake/kebab
/// segments first, then camelCase humps (including acronym runs).
fn split_token(token: &str) -> Vec<String> {
    let mut parts = Vec::new();
    for segment in token.split(['_', '-']) {
        if segment.is_empty() {
            continue;
        }
        let chars: Vec<char> = segment.chars().collect();
        let mut start = 0;
        for i in 1..chars.len() {
            let prev = chars[i - 1];
            let cur = chars[i];
            let next_lower = chars.get(i + 1).is_some_and(|c| c.is_lowercase());
            let boundary = (prev.is_lowercase() || prev.is_ascii_digit()) && cur.is_uppercase()
                || prev.is_uppercase() && cur.is_uppercase() && next_lower;
            if boundary {
                parts.push(chars[start..i].iter().collect::<String>().to_lowercase());
                start = i;
            }
        }
        parts.push(chars[start..].iter().collect::<String>().to_lowercase());
    }
    parts
}

fn singularize(term: &str) -> String {
    if term.len() <= 3
        || term.ends_with("ss")
        || term.ends_with("is")
        || term.ends_with("us")
    {
        return term.to_string();
    }
    if let Some(stem) = term.strip_suffix("ies") {
        return format!("{stem}y");
    }
    if term.ends_with("es") {
        let stem = &term[..term.len() - 2];
        if stem.ends_with(|c: char| matches!(c, 's' | 'x' | 'z'))
            || stem.ends_with("ch")
            || stem.ends_with("sh")
        {
            return stem.to_string();
        }
    }
    if term.ends_with('s') {
        return term[..term.len() - 1].to_string();
    }
    term.to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlossaryEntry {
    pub term: String,
    pub count: usize,
    /// Observed surface forms and their counts, e.g. `session_token: 4`.
    pub forms: BTreeMap<String, usize>,
    /// Up to `max_contexts` verbatim lines containing the term.
    pub contexts: Vec<String>,
}

/// Mine glossary entries from `texts` (code and prose alike). Only terms
/// seen at least twice graduate; stopwords never do. Sorted by frequency
/// descending, then term.
pub fn mine(texts: &[&str], max_contexts: usize) -> Vec<GlossaryEntry> {
    struct Draft {
        count: usize,
        forms: BTreeMap<String, usize>,
        contexts: Vec<String>,
    }
    let mut drafts: BTreeMap<String, Draft> = BTreeMap::new();
    for text in texts {
        for line in text.lines() {
            let tokens: Vec<&str> = line
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .filter(|t| !t.is_empty())
                .collect();
            for token in tokens {
                for part in split_token(token) {
                    if part.len() < 3 || STOPWORDS.contains(&part.as_str()) {
                        continue;
                    }
                    let canonical = singularize(&part);
                    let draft = drafts.entry(canonical).or_insert_with(|| Draft {
                        count: 0,
                        forms: BTreeMap::new(),
                        contexts: Vec::new(),
                    });
                    draft.count += 1;
                    *draft.forms.entry(part.clone()).or_insert(0) += 1;
                    let line_trimmed = line.trim();
                    if draft.contexts.len() < max_contexts
                        && !draft.contexts.iter().any(|c| c == line_trimmed)
                    {
                        draft.contexts.push(line_trimmed.to_string());
                    }
                }
            }
        }
    }
    let mut entries: Vec<GlossaryEntry> = drafts
        .into_iter()
        .filter(|(_, draft)| draft.count >= 2)
        .map(|(term, draft)| GlossaryEntry {
            term,
            count: draft.count,
            forms: draft.forms,
            contexts: draft.contexts,
        })
        .collect();
    entries.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.term.cmp(&b.term)));
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants_fold_into_one_canonical_term() {
        let texts = [
            "SessionToken validation happens in session_token.rs",
            "the session-tokens expire quickly; SessionTokens are refreshed",
        ];
        let entries = mine(&texts, 3);
        let token = entries.iter().find(|e| e.term == "session").unwrap();
        assert!(token.count >= 2);
        assert!(token.forms.contains_key("session"));
        let tokens_entry = entries.iter().find(|e| e.term == "token").unwrap();
        // token appears in SessionToken, session_token, session-tokens,
        // SessionTokens → canonical singular "token".
        assert!(tokens_entry.count >= 4);
        assert!(tokens_entry.forms.contains_key("tokens"));
    }

    #[test]
    fn stopwords_and_singletons_never_graduate() {
        let entries = mine(&["the and the of widget"], 2);
        assert!(entries.is_empty());
    }

    #[test]
    fn ranking_is_frequency_first_with_contexts() {
        let texts = [
            "parser handles tokens\nparser handles streams",
            "tokens tokens tokens everywhere",
        ];
        let entries = mine(&texts, 2);
        assert_eq!(entries[0].term, "token");
        assert!(!entries[0].contexts.is_empty());
        assert!(entries[0].contexts.len() <= 2);
    }
}
