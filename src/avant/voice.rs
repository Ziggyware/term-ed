//! AV-45 — Voice Command Grammar (spoken-style editor commands).
//!
//! Hands-free control for accessibility and for programming from the
//! couch: phrases are normalised (case folded, fillers like "um" and
//! "please" dropped, sentence punctuation trimmed from token ends
//! only — paths like `src/main.rs` survive) and matched against a
//! small template grammar. Templates are token sequences with
//! `{slot}` (one token), `{rest}` (the remainder), and `(optional)`
//! single tokens, matched by backtracking. The host maps the
//! resulting intent + slots to real commands; this module owns the
//! grammar, not the microphone (any ASR feeding final transcripts
//! works, on-device included).
//!
//! This is **not** dwell-to-invoke (AV-20): dwell infers intent from
//! cursor rest; voice understands explicit spoken intent.

use std::collections::BTreeMap;

const FILLERS: &[&str] = &["um", "uh", "erm", "please", "okay", "ok"];

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedCommand {
    pub intent: String,
    pub slots: BTreeMap<String, String>,
}

/// `(intent, template)` built-ins. `{name}` = one token slot,
/// `{rest}` = remainder slot, `(word)` = optional token.
pub fn builtin_templates() -> Vec<(&'static str, &'static str)> {
    vec![
        ("goto.definition", "go to definition"),
        ("find.references", "find (all) references"),
        ("rename.symbol", "rename (symbol) to {name}"),
        ("save.file", "save (file)"),
        ("open.file", "open file {rest}"),
        ("search.text", "search for {rest}"),
        ("close.tab", "close tab"),
        ("goto.line", "go to line {number}"),
        ("toggle.comment", "toggle comment"),
        ("undo", "undo"),
        ("redo", "redo"),
        ("next.tab", "next tab"),
        ("previous.tab", "previous tab"),
    ]
}

/// Normalise a transcript into matchable tokens.
pub fn normalise(phrase: &str) -> Vec<String> {
    phrase
        .split_whitespace()
        .map(|token| {
            token
                .trim_matches(|c| matches!(c, '.' | '!' | '?' | ',' | ';' | ':'))
                .to_ascii_lowercase()
        })
        .filter(|token| !token.is_empty() && !FILLERS.contains(&token.as_str()))
        .collect()
}

#[derive(Debug)]
enum TemplateToken {
    Literal(String),
    Optional(String),
    Slot(String),
    Rest(String),
}

fn parse_template(template: &str) -> Vec<TemplateToken> {
    template
        .split_whitespace()
        .map(|token| {
            if let Some(inner) = token.strip_prefix('{').and_then(|t| t.strip_suffix('}')) {
                if inner == "rest" {
                    TemplateToken::Rest(inner.to_string())
                } else {
                    TemplateToken::Slot(inner.to_string())
                }
            } else if let Some(inner) =
                token.strip_prefix('(').and_then(|t| t.strip_suffix(')'))
            {
                TemplateToken::Optional(inner.to_string())
            } else {
                TemplateToken::Literal(token.to_string())
            }
        })
        .collect()
}

fn matches(
    template: &[TemplateToken],
    tokens: &[String],
    ti: usize,
    pi: usize,
    slots: &mut BTreeMap<String, String>,
) -> bool {
    if ti == template.len() {
        return pi == tokens.len();
    }
    match &template[ti] {
        TemplateToken::Literal(word) => {
            pi < tokens.len()
                && &tokens[pi] == word
                && matches(template, tokens, ti + 1, pi + 1, slots)
        }
        TemplateToken::Optional(word) => {
            // Try consuming the token, then skipping it.
            if pi < tokens.len() && &tokens[pi] == word {
                if matches(template, tokens, ti + 1, pi + 1, slots) {
                    return true;
                }
            }
            matches(template, tokens, ti + 1, pi, slots)
        }
        TemplateToken::Slot(name) => {
            if pi >= tokens.len() {
                return false;
            }
            let previous = slots.insert(name.clone(), tokens[pi].clone());
            if matches(template, tokens, ti + 1, pi + 1, slots) {
                true
            } else {
                match previous {
                    Some(old) => {
                        slots.insert(name.clone(), old);
                    }
                    None => {
                        slots.remove(name);
                    }
                }
                false
            }
        }
        TemplateToken::Rest(name) => {
            if pi >= tokens.len() {
                return false;
            }
            // Rest is terminal in every built-in: take the remainder.
            slots.insert(name.clone(), tokens[pi..].join(" "));
            ti + 1 == template.len()
        }
    }
}

/// Parse a transcript against the built-in grammar (first full match
/// wins, in template order).
pub fn parse(phrase: &str) -> Option<ParsedCommand> {
    parse_with(phrase, &builtin_templates())
}

/// Parse against a caller-supplied grammar (user-extendable).
pub fn parse_with(phrase: &str, templates: &[(&str, &str)]) -> Option<ParsedCommand> {
    let tokens = normalise(phrase);
    if tokens.is_empty() {
        return None;
    }
    for (intent, template) in templates {
        let parsed = parse_template(template);
        let mut slots = BTreeMap::new();
        if matches(&parsed, &tokens, 0, 0, &mut slots) {
            return Some(ParsedCommand {
                intent: intent.to_string(),
                slots,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_commands_parse() {
        let cmd = parse("Go to definition!").unwrap();
        assert_eq!(cmd.intent, "goto.definition");
        assert_eq!(parse("undo").unwrap().intent, "undo");
        assert!(parse("blorp the frobnicate").is_none());
    }

    #[test]
    fn fillers_and_optionals_are_absorbed() {
        let cmd = parse("um please rename symbol to widget").unwrap();
        assert_eq!(cmd.intent, "rename.symbol");
        assert_eq!(cmd.slots.get("name").map(|s| s.as_str()), Some("widget"));
        // Optional token may be absent too.
        let cmd = parse("rename to gadget").unwrap();
        assert_eq!(cmd.slots.get("name").map(|s| s.as_str()), Some("gadget"));
    }

    #[test]
    fn rest_slots_capture_paths_and_phrases() {
        let cmd = parse("open file src/main.rs").unwrap();
        assert_eq!(cmd.intent, "open.file");
        assert_eq!(
            cmd.slots.get("rest").map(|s| s.as_str()),
            Some("src/main.rs")
        );
        let cmd = parse("search for parser failure").unwrap();
        assert_eq!(
            cmd.slots.get("rest").map(|s| s.as_str()),
            Some("parser failure")
        );
    }

    #[test]
    fn custom_grammars_extend_the_builtin_set() {
        let grammar = vec![("my.intent", "frobnicate {rest}")];
        let cmd = parse_with("frobnicate the widget", &grammar).unwrap();
        assert_eq!(cmd.intent, "my.intent");
    }
}
