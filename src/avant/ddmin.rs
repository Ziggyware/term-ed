//! AV-25 — Delta Debugging (ddmin failure minimisation).
//!
//! The classic Zeller–Hildebrandt algorithm: given a failing input
//! (log lines, a test corpus entry, a reproducer script) and a
//! pass/fail oracle, shrink the input to a 1-minimal failing subset
//! by chunk removal with increasing granularity. "Which three lines
//! of this 4,000-line trace actually crash it?" — answered
//! mechanically, usable as an editor command over agent-observed
//! failures, CI logs and fuzz corpus entries.
//!
//! This is **not** evaluation (in flight): ddmin does not score a
//! model; it minimises an artefact against an oracle the host owns.

/// Minimise `items` to a 1-minimal subset still satisfying
/// `failing`. If the full input does not fail, it is returned
/// unchanged (the oracle's precondition, made explicit).
pub fn ddmin<T: Clone>(items: &[T], failing: &dyn Fn(&[T]) -> bool) -> Vec<T> {
    if !failing(items) {
        return items.to_vec();
    }
    let mut current: Vec<T> = items.to_vec();
    let mut granularity: usize = 2;
    while current.len() >= 2 {
        let chunk_size = current.len().div_ceil(granularity).max(1);
        let mut reduced = false;

        // Phase 1: try removing each chunk.
        let mut start = 0;
        while start < current.len() {
            let end = (start + chunk_size).min(current.len());
            let mut candidate: Vec<T> = current[..start].to_vec();
            candidate.extend_from_slice(&current[end..]);
            if failing(&candidate) {
                current = candidate;
                granularity = (granularity - 1).max(2);
                reduced = true;
                break;
            }
            start = end;
        }
        if reduced {
            continue;
        }

        // Phase 2: try each chunk alone.
        let mut start = 0;
        while start < current.len() {
            let end = (start + chunk_size).min(current.len());
            let chunk = &current[start..end];
            if chunk.len() < current.len() && failing(chunk) {
                current = chunk.to_vec();
                granularity = 2;
                reduced = true;
                break;
            }
            start = end;
        }
        if reduced {
            continue;
        }

        // Phase 3: refine granularity, or stop at 1-minimality.
        if granularity >= current.len() {
            break;
        }
        granularity = (granularity * 2).min(current.len());
    }
    current
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimises_to_the_essential_lines() {
        let lines: Vec<String> = (0..20).map(|i| format!("line-{i}")).collect();
        let failing = |input: &[String]| {
            input.iter().any(|l| l == "line-3") && input.iter().any(|l| l == "line-17")
        };
        let minimal = ddmin(&lines, &failing);
        assert_eq!(minimal, vec!["line-3".to_string(), "line-17".to_string()]);
    }

    #[test]
    fn single_culprit_survives_alone() {
        let items: Vec<i32> = (0..50).collect();
        let minimal = ddmin(&items, &|input: &[i32]| input.contains(&42));
        assert_eq!(minimal, vec![42]);
    }

    #[test]
    fn already_minimal_input_is_unchanged() {
        let items = vec!["a".to_string(), "b".to_string()];
        let minimal = ddmin(&items, &|input: &[String]| input.len() == 2);
        assert_eq!(minimal, items);
    }

    #[test]
    fn non_failing_input_is_returned_unchanged() {
        let items: Vec<i32> = vec![1, 2, 3];
        assert_eq!(ddmin(&items, &|_: &[i32]| false), items);
    }

    #[test]
    fn empty_input_stays_empty() {
        let items: Vec<i32> = Vec::new();
        assert!(ddmin(&items, &|input: &[i32]| !input.is_empty()).is_empty());
    }
}
