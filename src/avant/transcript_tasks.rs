//! AV-80 — Transcript-to-Tasks Extractor.
//!
//! Meeting transcripts read like fog: decisions, questions, and promises
//! buried in small talk. This core parses `Speaker: text` lines and
//! classifies each into a task, decision, open question, or plain note,
//! harvesting `@owner` mentions and due hints (`tomorrow`, `by friday`,
//! `2026-01-05`). It is deliberately lexical — hosts can reclassify —
//! but it turns an hour of transcript into an actionable list in one
//! pure pass, ready to feed a capture inbox (AV-53) already shaped.
//!
//! This is **not** the voice command grammar (AV-45): that parses
//! commands spoken *to* the editor; this mines records spoken *about*
//! work, after the fact.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtractKind {
    Task,
    Decision,
    Question,
    Note,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtractedItem {
    pub kind: ExtractKind,
    pub speaker: String,
    pub text: String,
    pub owner: Option<String>,
    pub due_hint: Option<String>,
}

const WEEKDAYS: &[&str] = &[
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

fn find_owner(text: &str) -> Option<String> {
    for token in text.split_whitespace() {
        let token =
            token.trim_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '@'));
        if let Some(name) = token.strip_prefix('@')
            && !name.is_empty()
        {
            return Some(name.to_string());
        }
    }
    None
}

fn find_due(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("tomorrow") {
        return Some("tomorrow".to_string());
    }
    if lower.contains("next week") {
        return Some("next week".to_string());
    }
    if lower.contains("today") {
        return Some("today".to_string());
    }
    for day in WEEKDAYS {
        if lower.contains(&format!("by {day}")) || lower.contains(&format!("on {day}")) {
            return Some(day.to_string());
        }
    }
    // ISO date YYYY-MM-DD anywhere in the text.
    for token in text.split_whitespace() {
        let token = token.trim_matches(|c: char| !(c.is_ascii_digit() || c == '-'));
        let bytes: Vec<char> = token.chars().collect();
        if bytes.len() == 10
            && bytes[4] == '-'
            && bytes[7] == '-'
            && bytes
                .iter()
                .enumerate()
                .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
        {
            return Some(token.to_string());
        }
    }
    None
}

fn classify(text: &str) -> ExtractKind {
    let lower = text.to_ascii_lowercase();
    let trimmed = lower.trim();
    let starts_question = [
        "how", "what", "when", "where", "why", "who", "can", "could", "should", "is", "are", "do",
        "does",
    ]
    .iter()
    .any(|w| trimmed.starts_with(&format!("{w} ")) || trimmed == *w);
    if trimmed.ends_with('?') || starts_question {
        return ExtractKind::Question;
    }
    if [
        "decided",
        "decision:",
        "agreed",
        "going with",
        "we ship",
        "will ship",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        return ExtractKind::Decision;
    }
    if ["todo", "need to", "follow up", "please ", "action:", "@"]
        .iter()
        .any(|marker| lower.contains(marker))
        || [
            "add", "fix", "write", "send", "update", "check", "book", "prepare", "draft", "review",
            "ship",
        ]
        .iter()
        .any(|verb| trimmed.starts_with(&format!("{verb} ")))
    {
        return ExtractKind::Task;
    }
    ExtractKind::Note
}

/// Parse `Speaker: text` lines (bare lines get an empty speaker) and
/// classify each non-empty line.
pub fn extract(transcript: &str) -> Vec<ExtractedItem> {
    let mut items = Vec::new();
    for line in transcript.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (speaker, text) = match line.split_once(':') {
            Some((who, rest))
                if !who.is_empty() && who.len() <= 40 && !who.contains(' ')
                    || who.split_whitespace().count() <= 3 =>
            {
                (who.trim().to_string(), rest.trim().to_string())
            }
            _ => (String::new(), line.to_string()),
        };
        if text.is_empty() {
            continue;
        }
        items.push(ExtractedItem {
            kind: classify(&text),
            speaker,
            text: text.clone(),
            owner: find_owner(&text),
            due_hint: find_due(&text),
        });
    }
    items
}

/// Just the actionable items (tasks and open questions), in order.
pub fn actionable(transcript: &str) -> Vec<ExtractedItem> {
    extract(transcript)
        .into_iter()
        .filter(|item| matches!(item.kind, ExtractKind::Task | ExtractKind::Question))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> &'static str {
        "Ada: We decided to ship the beta on Friday\n\
         Ben: @Ada please draft the changelog by tomorrow\n\
         Cy: How will caching interact with refresh?\n\
         Ada: The hallway was loud today\n\
         Ben: Fix the flaky upload test"
    }

    #[test]
    fn lines_are_classified_with_speakers_attached() {
        let items = extract(sample());
        assert_eq!(items.len(), 5);
        assert_eq!(items[0].kind, ExtractKind::Decision);
        assert_eq!(items[0].speaker, "Ada");
        assert_eq!(items[1].kind, ExtractKind::Task);
        assert_eq!(items[2].kind, ExtractKind::Question);
        assert_eq!(items[3].kind, ExtractKind::Note);
        assert_eq!(items[4].kind, ExtractKind::Task);
    }

    #[test]
    fn owners_and_due_hints_are_harvested() {
        let items = extract(sample());
        assert_eq!(items[0].due_hint.as_deref(), Some("friday"));
        assert_eq!(items[1].owner.as_deref(), Some("Ada"));
        assert_eq!(items[1].due_hint.as_deref(), Some("tomorrow"));
        let dated = extract("Ada: launch on 2026-02-11");
        assert_eq!(dated[0].due_hint.as_deref(), Some("2026-02-11"));
    }

    #[test]
    fn actionable_filters_to_tasks_and_questions() {
        let items = actionable(sample());
        assert_eq!(items.len(), 3);
        assert!(
            items
                .iter()
                .all(|i| i.kind == ExtractKind::Task || i.kind == ExtractKind::Question)
        );
    }

    #[test]
    fn bare_lines_without_speakers_still_extract() {
        let items = extract("just a thought\nWhat about caching?");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].speaker, "");
        assert_eq!(items[1].kind, ExtractKind::Question);
    }
}
