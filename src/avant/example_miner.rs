//! AV-66 — Query-by-Example Edit Miner.
//!
//! Show the editor one edit — `log ( level )` became `trace ( level )` —
//! and it should find the other places the same edit belongs. This core
//! generalises a before/after token pair into a single-span edit template
//! (common prefix + common suffix + one replaced span), then mines
//! candidate snippets for sites matching the before-shape and proposes
//! the transferred after-text with the captured span preserved. Tokens
//! are whitespace-separated, so spaced code (`log ( x )`) mines cleanly;
//! dense code can be pre-spaced by the host's tokenizer.
//!
//! This is **not** type-directed synthesis (AV-24): that constructs new
//! programs from components; this propagates one human edit to analogous
//! sites.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditTemplate {
    pub prefix: Vec<String>,
    pub suffix: Vec<String>,
    /// True when the before-span between prefix and suffix is a replaced
    /// span (must capture ≥1 token); false for pure insertions.
    pub before_hole: bool,
    /// The exemplar's after-span tokens, replayed at each mined site.
    pub after_replacement: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditSite {
    /// Index into the candidate list that was mined.
    pub index: usize,
    pub before: String,
    /// Tokens captured from the before-span at this site.
    pub capture: Vec<String>,
    /// Proposed after-text at this site.
    pub after: String,
}

fn tokenize(text: &str) -> Vec<String> {
    text.split_whitespace().map(|t| t.to_string()).collect()
}

/// Generalise one exemplar edit into a template via longest common
/// token prefix/suffix. The differing middle of `before` becomes the
/// captured span; the differing middle of `after` becomes the literal
/// replacement replayed everywhere the template matches.
pub fn generalize(before: &str, after: &str) -> EditTemplate {
    let before_tokens = tokenize(before);
    let after_tokens = tokenize(after);
    let mut prefix_len = 0;
    while prefix_len < before_tokens.len()
        && prefix_len < after_tokens.len()
        && before_tokens[prefix_len] == after_tokens[prefix_len]
    {
        prefix_len += 1;
    }
    let mut suffix_len = 0;
    while suffix_len < before_tokens.len() - prefix_len
        && suffix_len < after_tokens.len() - prefix_len
        && before_tokens[before_tokens.len() - 1 - suffix_len]
            == after_tokens[after_tokens.len() - 1 - suffix_len]
    {
        suffix_len += 1;
    }
    let suffix_start_before = before_tokens.len() - suffix_len;
    EditTemplate {
        prefix: before_tokens[..prefix_len].to_vec(),
        suffix: before_tokens[suffix_start_before..].to_vec(),
        before_hole: suffix_start_before > prefix_len,
        after_replacement: after_tokens[prefix_len..after_tokens.len() - suffix_len].to_vec(),
    }
}

/// Try to match `template`'s before-shape inside `candidate` tokens.
/// Returns `(start, capture)` for the first workable site: prefix must
/// occur contiguously, then the capture (≥1 token for a hole), then the
/// suffix contiguously.
fn match_at(template: &EditTemplate, candidate: &[String]) -> Option<(usize, Vec<String>)> {
    let plen = template.prefix.len();
    let slen = template.suffix.len();
    if candidate.len() < plen + slen + usize::from(template.before_hole) {
        return None;
    }
    for start in 0..=candidate.len().saturating_sub(plen + slen) {
        if candidate[start..start + plen] != template.prefix[..] {
            continue;
        }
        let capture_start = start + plen;
        let min_capture = usize::from(template.before_hole);
        // Earliest suffix occurrence leaving room for the capture.
        let mut suffix_at = capture_start + min_capture;
        while suffix_at + slen <= candidate.len() {
            if candidate[suffix_at..suffix_at + slen] == template.suffix[..] {
                return Some((start, candidate[capture_start..suffix_at].to_vec()));
            }
            suffix_at += 1;
        }
    }
    None
}

fn render(prefix: &[String], replacement: &[String], suffix: &[String]) -> String {
    let mut tokens: Vec<&str> = Vec::new();
    tokens.extend(prefix.iter().map(|t| t.as_str()));
    tokens.extend(replacement.iter().map(|t| t.as_str()));
    tokens.extend(suffix.iter().map(|t| t.as_str()));
    tokens.join(" ")
}

/// Mine `candidates` for sites matching `template`'s before-shape and
/// propose the transferred edit at each site.
pub fn find_sites(template: &EditTemplate, candidates: &[&str]) -> Vec<EditSite> {
    let mut sites = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        let tokens = tokenize(candidate);
        if let Some((_, capture)) = match_at(template, &tokens) {
            sites.push(EditSite {
                index,
                before: (*candidate).to_string(),
                capture,
                after: render(
                    &template.prefix,
                    &template.after_replacement,
                    &template.suffix,
                ),
            });
        }
    }
    sites
}

/// Transfer the exemplar edit onto one candidate snippet, if it matches.
pub fn transfer(template: &EditTemplate, candidate: &str) -> Option<String> {
    let tokens = tokenize(candidate);
    match_at(template, &tokens).map(|_| {
        render(
            &template.prefix,
            &template.after_replacement,
            &template.suffix,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_edit_generalises_and_transfers() {
        // Only the changed token becomes the captured span; the shared
        // context `( level )` stays literal, so sites must share it.
        let template = generalize("log ( level )", "trace ( level )");
        assert!(template.prefix.is_empty());
        assert_eq!(template.suffix, vec!["(", "level", ")"]);
        assert!(template.before_hole);
        assert_eq!(template.after_replacement, vec!["trace"]);
        let sites = find_sites(
            &template,
            &["log ( level )", "print ( level )", "warn ( level ) now"],
        );
        assert_eq!(sites.len(), 3);
        assert_eq!(sites[0].capture, vec!["log"]);
        assert_eq!(sites[0].after, "trace ( level )");
        assert_eq!(sites[2].capture, vec!["warn"]);
        assert_eq!(
            transfer(&template, "log ( level )"),
            Some("trace ( level )".to_string())
        );
    }

    #[test]
    fn insertion_edit_has_no_hole_and_injects_the_replacement() {
        let template = generalize("open ( path )", "open ( path , cache )");
        assert!(!template.before_hole);
        assert_eq!(template.after_replacement, vec![",", "cache"]);
        assert_eq!(
            transfer(&template, "open ( path )"),
            Some("open ( path , cache )".to_string())
        );
    }

    #[test]
    fn non_matching_candidates_are_skipped() {
        let template = generalize("log ( level )", "trace ( level )");
        // Different literal context `( error )` does not match `( level )`.
        assert!(transfer(&template, "log ( error )").is_none());
        assert!(find_sites(&template, &[]).is_empty());
    }

    #[test]
    fn identical_exemplar_is_a_noop_template() {
        let template = generalize("a b c", "a b c");
        assert!(!template.before_hole);
        assert!(template.after_replacement.is_empty());
        assert_eq!(transfer(&template, "a b c"), Some("a b c".to_string()));
    }
}
