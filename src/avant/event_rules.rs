//! AV-74 — Event Rule Daemon.
//!
//! Macros (AV-41) fire when the user asks. Rules fire when the world
//!changes. This core evaluates a small rule set over a chronological
//! event stream — file saved under `src/`, a diagnostic lands, a search
//! completes — and decides which actions fire, honouring per-rule
//! cooldowns so a flapping event cannot spam the user. Matching is
//! kind equality plus a path prefix; decisions are returned for every
//! match (applied or cooling-down) so hosts can explain silence too.
//!
//! This is **not** the interruption thermostat (AV-07): that batches
//! notices by attention; this is user-authored automation over events.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// Host-defined kind string, e.g. `"file-saved"`, `"diagnostic"`.
    pub kind: String,
    pub path: String,
    /// Logical minutes; cooldowns compare against this clock.
    pub minute: u64,
}

impl Event {
    pub fn new(kind: impl Into<String>, path: impl Into<String>, minute: u64) -> Self {
        Self {
            kind: kind.into(),
            path: path.into(),
            minute,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub id: String,
    pub event_kind: String,
    /// Empty matches every path; otherwise a plain prefix on the path.
    pub path_prefix: String,
    pub action: String,
    pub cooldown_minutes: u64,
}

impl Rule {
    pub fn new(
        id: impl Into<String>,
        event_kind: impl Into<String>,
        path_prefix: impl Into<String>,
        action: impl Into<String>,
        cooldown_minutes: u64,
    ) -> Self {
        Self {
            id: id.into(),
            event_kind: event_kind.into(),
            path_prefix: path_prefix.into(),
            action: action.into(),
            cooldown_minutes,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleDecision {
    pub rule_id: String,
    pub action: String,
    pub event_index: usize,
    pub applied: bool,
    pub reason: String,
}

fn matches(rule: &Rule, event: &Event) -> bool {
    rule.event_kind == event.kind
        && (rule.path_prefix.is_empty() || event.path.starts_with(&rule.path_prefix))
}

/// Evaluate `rules` over `events` in order. `events` are assumed
/// chronological by `minute`; cooldowns are measured from each rule's
/// last *applied* firing, and the exact boundary minute fires again.
pub fn evaluate(rules: &[Rule], events: &[Event]) -> Vec<RuleDecision> {
    let mut last_applied: Vec<Option<u64>> = vec![None; rules.len()];
    let mut decisions = Vec::new();
    for (index, event) in events.iter().enumerate() {
        for (rule_index, rule) in rules.iter().enumerate() {
            if !matches(rule, event) {
                continue;
            }
            let cooled = match last_applied[rule_index] {
                None => true,
                Some(last) => event.minute >= last.saturating_add(rule.cooldown_minutes),
            };
            if cooled {
                last_applied[rule_index] = Some(event.minute);
                decisions.push(RuleDecision {
                    rule_id: rule.id.clone(),
                    action: rule.action.clone(),
                    event_index: index,
                    applied: true,
                    reason: "matched".to_string(),
                });
            } else {
                decisions.push(RuleDecision {
                    rule_id: rule.id.clone(),
                    action: rule.action.clone(),
                    event_index: index,
                    applied: false,
                    reason: "cooldown".to_string(),
                });
            }
        }
    }
    decisions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_rules_fire_and_others_stay_silent() {
        let rules = vec![
            Rule::new("fmt", "file-saved", "src/", "format-file", 0),
            Rule::new("lint", "diagnostic", "", "open-problems", 0),
        ];
        let events = vec![
            Event::new("file-saved", "docs/readme.md", 0),
            Event::new("file-saved", "src/main.rs", 1),
            Event::new("diagnostic", "src/main.rs", 2),
        ];
        let decisions = evaluate(&rules, &events);
        assert_eq!(decisions.len(), 2);
        assert_eq!(decisions[0].rule_id, "fmt");
        assert_eq!(decisions[0].event_index, 1);
        assert_eq!(decisions[1].rule_id, "lint");
        assert!(decisions.iter().all(|d| d.applied));
    }

    #[test]
    fn cooldown_suppresses_until_the_exact_boundary() {
        let rules = vec![Rule::new("save-hook", "file-saved", "", "backup", 10)];
        let events = vec![
            Event::new("file-saved", "a.rs", 100),
            Event::new("file-saved", "a.rs", 105),
            Event::new("file-saved", "a.rs", 110),
        ];
        let decisions = evaluate(&rules, &events);
        let applied: Vec<bool> = decisions.iter().map(|d| d.applied).collect();
        assert_eq!(applied, vec![true, false, true]);
        assert_eq!(decisions[1].reason, "cooldown");
    }

    #[test]
    fn rules_are_independent_and_empty_inputs_are_safe() {
        let rules = vec![
            Rule::new("r1", "file-saved", "", "one", 60),
            Rule::new("r2", "file-saved", "", "two", 0),
        ];
        let events = vec![
            Event::new("file-saved", "a.rs", 0),
            Event::new("file-saved", "a.rs", 1),
        ];
        let decisions = evaluate(&rules, &events);
        assert_eq!(decisions.len(), 4);
        assert!(
            decisions
                .iter()
                .filter(|d| d.rule_id == "r2")
                .all(|d| d.applied)
        );
        assert!(evaluate(&[], &events).is_empty());
        assert!(evaluate(&rules, &[]).is_empty());
    }
}
