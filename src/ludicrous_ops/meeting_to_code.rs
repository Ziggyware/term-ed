//! 18. Meeting-to-code: decisions, actions, criteria, questions.
#[allow(unused_imports)]
use super::*;

// ============================================================ 18. meeting→code

#[derive(Debug, Clone, PartialEq)]
pub(super) struct MeetingItem {
    pub(super) kind: &'static str, // decision | action | criterion | question
    pub(super) owner: String,
    pub(super) text: String,
    pub(super) line: usize,
}

pub(super) fn split_statements(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in line.chars() {
        cur.push(c);
        if matches!(c, '.' | '?' | '!' | ';') {
            let s = cur.trim().to_string();
            if s.len() > 2 {
                out.push(s);
            }
            cur = String::new();
        }
    }
    let s = cur.trim().to_string();
    if s.len() > 2 {
        out.push(s);
    }
    out
}

/// "Alice: …" / "Alice Smith: …" speaker prefix, excluding known labels.
pub(super) fn speaker_of(line: &str) -> Option<(String, String)> {
    let (prefix, rest) = line.split_once(':')?;
    let p = prefix.trim();
    let labels = [
        "todo",
        "action",
        "decision",
        "decided",
        "note",
        "owner",
        "question",
        "criteria",
        "acceptance",
    ];
    if p.is_empty()
        || p.split_whitespace().count() > 3
        || !p
            .chars()
            .all(|c| c.is_ascii_alphabetic() || c == ' ' || c == '-')
        || labels.contains(&p.to_lowercase().as_str())
    {
        return None;
    }
    Some((p.to_string(), rest.trim().to_string()))
}

pub(super) fn extract_owner(text: &str, speaker: &str) -> String {
    let lower = text.to_lowercase();
    // @name
    if let Some(at) = text.find('@')
        && let Some((name, _)) = ident_at(text, at + 1)
    {
        return name;
    }
    for marker in ["assigned to ", "owner: ", "owner is ", "assignee: "] {
        if let Some(pos) = lower.find(marker) {
            let rest = text[pos + marker.len()..].trim_start();
            if let Some((name, _)) = ident_at(rest, 0) {
                return name;
            }
        }
    }
    // "Alice will …" / "Alice to …" at statement start.
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() >= 3 {
        let first = words[0].trim_matches(|c: char| !c.is_ascii_alphabetic());
        if first
            .chars()
            .next()
            .map(|c| c.is_ascii_uppercase())
            .unwrap_or(false)
            && matches!(
                words[1].to_lowercase().as_str(),
                "will" | "to" | "should" | "owns"
            )
            && !matches!(
                first.to_lowercase().as_str(),
                "we" | "the" | "this" | "it" | "decision" | "i"
            )
        {
            return first.to_string();
        }
    }
    if lower.contains("i will") || lower.contains("i'll") || lower.contains("i can take") {
        return if speaker.is_empty() {
            "me".into()
        } else {
            speaker.to_string()
        };
    }
    if !speaker.is_empty() && (lower.contains("todo") || lower.contains("action")) {
        return speaker.to_string();
    }
    String::new()
}

pub(super) fn extract_meeting(text: &str) -> Vec<MeetingItem> {
    let mut items: Vec<MeetingItem> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let push = |kind: &'static str,
                owner: String,
                stmt: &str,
                line: usize,
                items: &mut Vec<MeetingItem>,
                seen: &mut BTreeSet<String>,
                counts: &mut BTreeMap<&str, usize>| {
        let clean = trunc(&one_line(stmt), 240);
        let key = format!("{kind}:{}", clean.to_lowercase());
        if clean.len() < 4 || !seen.insert(key) {
            return;
        }
        let n = counts.entry(kind).or_default();
        if *n >= MAX_ITEMS_PER_KIND {
            return;
        }
        *n += 1;
        items.push(MeetingItem {
            kind,
            owner,
            text: clean,
            line,
        });
    };
    for (idx, raw_line) in text.lines().enumerate() {
        let lineno = idx + 1;
        let line = raw_line
            .trim()
            .trim_start_matches(['-', '*', '•', ' '])
            .trim();
        if line.is_empty() {
            continue;
        }
        let (speaker, body) = match speaker_of(line) {
            Some((s, rest)) => (s, rest),
            None => (String::new(), line.to_string()),
        };
        for stmt in split_statements(&body) {
            let l = stmt.to_lowercase();
            let is_question = stmt.trim_end().ends_with('?')
                || [
                    "open question",
                    "tbd",
                    "unclear",
                    "unknown whether",
                    "need to decide",
                    "decide whether",
                    "question:",
                ]
                .iter()
                .any(|p| l.contains(p));
            let is_decision = [
                "decided",
                "decision:",
                "agreed",
                "we will go with",
                "go with ",
                "chosen",
                "approved",
                "resolved",
                "settled on",
                "final call",
                "consensus",
            ]
            .iter()
            .any(|p| l.contains(p));
            let owner = extract_owner(&stmt, &speaker);
            let is_action = [
                "todo",
                "action item",
                "action:",
                "assigned to",
                "follow up",
                "follow-up",
                "we need to",
                "i will",
                "i'll",
                "task:",
            ]
            .iter()
            .any(|p| l.contains(p))
                || (!owner.is_empty()
                    && (l.contains(" will ") || l.contains(" to ") || l.contains('@')));
            let is_criterion = [
                "acceptance",
                "done when",
                "must ",
                "should ",
                "shall ",
                "criteria",
                "given ",
                "requirement",
            ]
            .iter()
            .any(|p| l.contains(p));
            if is_decision {
                push(
                    "decision",
                    owner.clone(),
                    &stmt,
                    lineno,
                    &mut items,
                    &mut seen,
                    &mut counts,
                );
            }
            if is_action && !is_decision {
                push(
                    "action",
                    owner.clone(),
                    &stmt,
                    lineno,
                    &mut items,
                    &mut seen,
                    &mut counts,
                );
            }
            if is_criterion && !is_decision && !is_question {
                push(
                    "criterion",
                    String::new(),
                    &stmt,
                    lineno,
                    &mut items,
                    &mut seen,
                    &mut counts,
                );
            }
            if is_question {
                push(
                    "question",
                    String::new(),
                    &stmt,
                    lineno,
                    &mut items,
                    &mut seen,
                    &mut counts,
                );
            }
        }
    }
    items
}

pub(super) fn meeting_markdown(items: &[MeetingItem]) -> String {
    let mut s =
        String::from("# Meeting → code\n\nGenerated by term-ed ludicrous meeting_to_code.\n");
    for (kind, heading) in [
        ("decision", "Decisions"),
        ("action", "Action items"),
        ("criterion", "Acceptance criteria"),
        ("question", "Open questions"),
    ] {
        s.push_str(&format!("\n## {heading}\n\n"));
        let group: Vec<&MeetingItem> = items.iter().filter(|i| i.kind == kind).collect();
        if group.is_empty() {
            s.push_str("- (none extracted)\n");
        }
        for item in group {
            let owner = if item.owner.is_empty() {
                String::new()
            } else {
                format!(" (@{})", item.owner)
            };
            if kind == "action" {
                s.push_str(&format!(
                    "- [ ] {}{} _(line {})_\n",
                    item.text, owner, item.line
                ));
            } else {
                s.push_str(&format!(
                    "- {}{} _(line {})_\n",
                    item.text, owner, item.line
                ));
            }
        }
    }
    s
}

pub(super) fn meeting_json(items: &[MeetingItem]) -> String {
    let mut s = String::from("{\n");
    for (idx, kind) in ["decision", "action", "criterion", "question"]
        .iter()
        .enumerate()
    {
        let plural = match *kind {
            "criterion" => "criteria".to_string(),
            other => format!("{other}s"),
        };
        s.push_str(&format!("  \"{plural}\": ["));
        let group: Vec<&MeetingItem> = items.iter().filter(|i| &i.kind == kind).collect();
        for (i, item) in group.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&format!(
                "\n    {{\"text\": \"{}\", \"owner\": \"{}\", \"line\": {}}}",
                json_escape(&item.text),
                json_escape(&item.owner),
                item.line
            ));
        }
        if !group.is_empty() {
            s.push_str("\n  ");
        }
        s.push(']');
        if idx < 3 {
            s.push(',');
        }
        s.push('\n');
    }
    s.push_str("}\n");
    s
}

/// 18 · Transcript (input, or the active file) → decisions, action items
/// with owners, acceptance criteria, open questions. Writes tasks markdown
/// + plan JSON under `.termed/ludicrous/`.
pub fn meeting_to_code(
    root: &Path,
    input: &str,
    active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let text = if !input.trim().is_empty() {
        input.to_string()
    } else if let Some((_, t)) = active {
        t.to_string()
    } else {
        String::new()
    };
    if text.trim().is_empty() {
        row(
            &mut rows,
            "18 · Meeting → code — no transcript",
            "pass the transcript as input or open it as the active file",
        );
        return rows;
    }
    let items = extract_meeting(&text);
    let count = |kind: &str| items.iter().filter(|i| i.kind == kind).count();
    let md_path = write_ludicrous(root, "meeting_tasks.md", &meeting_markdown(&items));
    let json_path = write_ludicrous(root, "meeting_plan.json", &meeting_json(&items));
    row(
        &mut rows,
        format!(
            "18 · Meeting → code — {} decision(s), {} action(s), {} criteria, {} question(s)",
            count("decision"),
            count("action"),
            count("criterion"),
            count("question")
        ),
        format!(
            "written: {} · {}",
            md_path
                .as_ref()
                .map(|p| rel(root, p))
                .unwrap_or_else(|| "(md write failed)".into()),
            json_path
                .as_ref()
                .map(|p| rel(root, p))
                .unwrap_or_else(|| "(json write failed)".into())
        ),
    );
    if items.is_empty() {
        row(
            &mut rows,
            "Nothing extracted",
            "looked for decided/agreed, TODO/will/assigned-to with owners, must/should/done-when, and ?/TBD open questions",
        );
        return rows;
    }
    for (kind, label) in [
        ("decision", "Decision"),
        ("action", "Action"),
        ("criterion", "Criterion"),
        ("question", "Question"),
    ] {
        for item in items.iter().filter(|i| i.kind == kind) {
            row(
                &mut rows,
                format!("{label}: {}", item.text),
                format!(
                    "line {}{}",
                    item.line,
                    if item.owner.is_empty() {
                        if kind == "action" {
                            " · owner: UNASSIGNED — assign before planning".to_string()
                        } else {
                            String::new()
                        }
                    } else {
                        format!(" · owner: {}", item.owner)
                    }
                ),
            );
        }
    }
    rows
}


#[cfg(test)]
mod tests {
    use super::super::*;

    // ---- 18 meeting to code ----

    #[test]
    fn extracts_decisions_actions_criteria_questions() {
        let transcript = "Alice: We decided to go with Postgres for storage.\n\
                          Bob: I will write the migration by Friday.\n\
                          TODO: @carol update the docs.\n\
                          The API must return 404 for missing records.\n\
                          It should respond within 200ms.\n\
                          What about offline sync?\n\
                          Open question: TBD on pricing.\n";
        let items = extract_meeting(transcript);
        let by_kind = |k: &str| items.iter().filter(|i| i.kind == k).collect::<Vec<_>>();
        assert_eq!(by_kind("decision").len(), 1, "{items:?}");
        let actions = by_kind("action");
        assert!(actions.iter().any(|a| a.owner == "Bob"), "{actions:?}");
        assert!(actions.iter().any(|a| a.owner == "carol"), "{actions:?}");
        assert!(by_kind("criterion").len() >= 2, "{items:?}");
        assert_eq!(by_kind("question").len(), 2, "{items:?}");
    }

    #[test]
    fn meeting_writes_md_and_json_under_ludicrous() {
        let root = temp_root("meeting");
        let rows = meeting_to_code(
            &root,
            "We agreed to ship Friday. Dana will cut the release. It must pass CI.",
            None,
        );
        assert!(rows[0].0.contains("1 decision"), "{rows:?}");
        let md = fs::read_to_string(root.join(".termed/ludicrous/meeting_tasks.md")).unwrap();
        assert!(md.contains("- [ ]") && md.contains("Dana"), "{md}");
        let json = fs::read_to_string(root.join(".termed/ludicrous/meeting_plan.json")).unwrap();
        assert!(
            json.contains("\"decisions\"") && json.contains("\"owner\": \"Dana\""),
            "{json}"
        );
        // Nothing written outside .termed/ludicrous.
        assert!(!root.join("meeting_tasks.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn meeting_falls_back_to_active_file() {
        let root = temp_root("meeting-active");
        let path = root.join("notes.txt");
        let rows = meeting_to_code(
            &root,
            "",
            Some((&path, "Decision: use SQLite. Must work offline.")),
        );
        assert!(rows[0].0.contains("1 decision"), "{rows:?}");
        let _ = fs::remove_dir_all(&root);
    }
}
