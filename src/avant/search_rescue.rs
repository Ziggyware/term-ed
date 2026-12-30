//! AV-72 — Zero-Result Search Rescue.
//!
//! "No results" is where search feels broken — usually the query, not
//! the corpus, is at fault: camelCase pasted into a snake_case repo,
//! plurals where singulars live, stopwords diluting a phrase. This core
//! takes a failed query and proposes ranked rescue reformulations:
//! drop stopwords, split identifiers, singularise, strip punctuation,
//! and fall back to prefix search. Pure string surgery with reasons;
//! the host re-runs whichever rescue the user accepts.
//!
//! This is **not** query planning (in flight): that plans retrieval for
//! the agent up front; this repairs a human query that already failed.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RescueKind {
    DropStopwords,
    SplitIdentifier,
    Singularize,
    StripPunctuation,
    PrefixSearch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RescueSuggestion {
    pub query: String,
    pub kind: RescueKind,
    pub reason: String,
}

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "for", "in", "is", "of", "on", "or", "the", "to", "with",
];

fn split_identifier(token: &str) -> Vec<String> {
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
            if ((prev.is_lowercase() || prev.is_ascii_digit()) && cur.is_uppercase())
                || (prev.is_uppercase() && cur.is_uppercase() && next_lower)
            {
                parts.push(chars[start..i].iter().collect::<String>().to_lowercase());
                start = i;
            }
        }
        parts.push(chars[start..].iter().collect::<String>().to_lowercase());
    }
    parts
}

fn singularize(token: &str) -> String {
    if token.len() <= 3 || token.ends_with("ss") || token.ends_with("is") || token.ends_with("us") {
        return token.to_string();
    }
    if let Some(stem) = token.strip_suffix("ies") {
        return format!("{stem}y");
    }
    if let Some(stem) = token.strip_suffix("es")
        && (stem.ends_with(['s', 'x', 'z']) || stem.ends_with("ch") || stem.ends_with("sh"))
    {
        return stem.to_string();
    }
    if let Some(stem) = token.strip_suffix('s') {
        return stem.to_string();
    }
    token.to_string()
}

fn push_unique(out: &mut Vec<RescueSuggestion>, suggestion: RescueSuggestion) {
    if suggestion.query.trim().is_empty() {
        return;
    }
    if !out.iter().any(|s| s.query == suggestion.query) {
        out.push(suggestion);
    }
}

/// Ranked rescue reformulations for a query that returned nothing.
pub fn rescue(query: &str) -> Vec<RescueSuggestion> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let tokens: Vec<&str> = query.split_whitespace().collect();
    let mut out: Vec<RescueSuggestion> = Vec::new();

    let kept: Vec<&str> = tokens
        .iter()
        .filter(|t| !STOPWORDS.contains(&t.to_ascii_lowercase().as_str()))
        .copied()
        .collect();
    if kept.len() < tokens.len() && !kept.is_empty() {
        push_unique(
            &mut out,
            RescueSuggestion {
                query: kept.join(" "),
                kind: RescueKind::DropStopwords,
                reason: "stopwords were diluting the match".to_string(),
            },
        );
    }

    let split: Vec<String> = tokens.iter().flat_map(|t| split_identifier(t)).collect();
    let split_query = split.join(" ");
    if split_query != query {
        push_unique(
            &mut out,
            RescueSuggestion {
                query: split_query,
                kind: RescueKind::SplitIdentifier,
                reason: "identifiers split into words (camelCase/snake_case)".to_string(),
            },
        );
    }

    let singular: Vec<String> = tokens
        .iter()
        .map(|t| singularize(&t.to_ascii_lowercase()))
        .collect();
    let singular_query = singular.join(" ");
    if singular_query != query {
        push_unique(
            &mut out,
            RescueSuggestion {
                query: singular_query,
                kind: RescueKind::Singularize,
                reason: "plurals singularised".to_string(),
            },
        );
    }

    let stripped: Vec<String> = tokens
        .iter()
        .map(|t| {
            t.chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect::<String>()
        })
        .filter(|t| !t.is_empty())
        .collect();
    let stripped_query = stripped.join(" ");
    if stripped_query != query && !stripped_query.is_empty() {
        push_unique(
            &mut out,
            RescueSuggestion {
                query: stripped_query,
                kind: RescueKind::StripPunctuation,
                reason: "punctuation removed".to_string(),
            },
        );
    }

    if let Some(first) = tokens.first()
        && first.len() >= 3
        && !first.contains('*')
    {
        push_unique(
            &mut out,
            RescueSuggestion {
                query: format!("{first}*"),
                kind: RescueKind::PrefixSearch,
                reason: "prefix search on the first word".to_string(),
            },
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopwords_drop_first() {
        let suggestions = rescue("the session token handler");
        assert_eq!(suggestions[0].kind, RescueKind::DropStopwords);
        assert_eq!(suggestions[0].query, "session token handler");
    }

    #[test]
    fn camel_and_snake_identifiers_split() {
        let suggestions = rescue("SessionTokenValidator");
        assert!(
            suggestions
                .iter()
                .any(|s| s.kind == RescueKind::SplitIdentifier
                    && s.query == "session token validator")
        );
        let snake = rescue("session_token");
        assert!(snake.iter().any(|s| s.query == "session token"));
    }

    #[test]
    fn plurals_singularise_and_prefix_falls_back_last() {
        let suggestions = rescue("tokens handlers");
        assert!(suggestions.iter().any(|s| s.query == "token handler"));
        assert_eq!(suggestions.last().unwrap().kind, RescueKind::PrefixSearch);
        assert_eq!(suggestions.last().unwrap().query, "tokens*");
    }

    #[test]
    fn empty_and_tiny_queries_are_safe() {
        assert!(rescue("  ").is_empty());
        // A 2-char query gets no prefix rescue.
        assert!(
            rescue("ab")
                .iter()
                .all(|s| s.kind != RescueKind::PrefixSearch)
        );
    }
}
