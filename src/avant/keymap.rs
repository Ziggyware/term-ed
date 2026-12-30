//! AV-42 — Keymap Chord Planner (conflict-free personal bindings).
//!
//! Custom keymaps are roadmap material, but the moment users bind
//! their own chords they hit conflicts and shadowed sequences
//! (`Ctrl+K` silently eating `Ctrl+K S`). This planner is the logic
//! layer: chords are normalised (modifier order canonicalised, case
//! folded) so `Ctrl+K`, `k+ctrl` and `CTRL+k` are recognised as the
//! same chord; exact-duplicate assignments and prefix shadows are
//! reported as pairs; and `suggest` picks the cheapest unclaimed
//! chord from candidates by a finger-travel cost model (home-row
//! keys cheap, modifier stacks and number rows expensive).
//!
//! This empowers the user's own configuration — no agent involved,
//! and nothing here is a permission (contrast scoped permissions,
//! in flight): it is ergonomics over strings.

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub action: String,
    pub chord: String,
}

impl Binding {
    pub fn new(action: impl Into<String>, chord: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            chord: normalize(&chord.into()),
        }
    }
}

const MODIFIER_ORDER: &[&str] = &["ctrl", "alt", "shift", "super", "meta", "cmd", "win"];

fn normalize_step(step: &str) -> String {
    let parts: Vec<String> = step
        .split('+')
        .map(|p| p.trim().to_ascii_lowercase())
        .filter(|p| !p.is_empty())
        .collect();
    let mut mods: Vec<String> = Vec::new();
    for modifier in MODIFIER_ORDER {
        if parts.iter().any(|p| p == modifier) {
            mods.push(modifier.to_string());
        }
    }
    let modifier_set: std::collections::BTreeSet<&str> = MODIFIER_ORDER.iter().copied().collect();
    let keys: Vec<String> = parts
        .iter()
        .filter(|p| !modifier_set.contains(p.as_str()))
        .cloned()
        .collect();
    mods.into_iter().chain(keys).collect::<Vec<_>>().join("+")
}

/// Canonical chord form: lowercase, trimmed, modifiers first in a
/// fixed order within each step, remaining keys in given order.
/// Whitespace separates steps in a chord sequence, so
/// `"Ctrl+K Ctrl+S"` (or `"ctrl+k s"`) normalises step by step and
/// `"ctrl+k"` is a genuine prefix of it.
pub fn normalize(chord: &str) -> String {
    // Spaces around '+' are spelling, not step separators.
    let compact = chord
        .replace(" + ", "+")
        .replace(" +", "+")
        .replace("+ ", "+");
    compact
        .split_whitespace()
        .map(normalize_step)
        .filter(|step| !step.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn tokens(chord: &str) -> Vec<String> {
    normalize(chord)
        .split(['+', ' '])
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// True when `a` is a strict token-prefix of `b` (a shadowed chord
/// or chord sequence).
fn is_prefix(a: &str, b: &str) -> bool {
    let a_tokens = tokens(a);
    let b_tokens = tokens(b);
    !a_tokens.is_empty()
        && a_tokens.len() < b_tokens.len()
        && b_tokens[..a_tokens.len()] == a_tokens[..]
}

/// All action pairs (sorted a<b) bound to the identical chord.
pub fn find_conflicts(bindings: &[Binding]) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for i in 0..bindings.len() {
        for j in (i + 1)..bindings.len() {
            if bindings[i].chord == bindings[j].chord {
                let mut pair = (bindings[i].action.clone(), bindings[j].action.clone());
                if pair.0 > pair.1 {
                    std::mem::swap(&mut pair.0, &mut pair.1);
                }
                pairs.push(pair);
            }
        }
    }
    pairs.sort();
    pairs.dedup();
    pairs
}

/// All (shorter, longer) action pairs where the shorter chord shadows
/// the longer one (typed prefix of a chord sequence).
pub fn find_shadows(bindings: &[Binding]) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for a in bindings {
        for b in bindings {
            if a.action != b.action && is_prefix(&a.chord, &b.chord) {
                pairs.push((a.action.clone(), b.action.clone()));
            }
        }
    }
    pairs.sort();
    pairs.dedup();
    pairs
}

/// Finger-travel-ish cost of a chord: modifiers and far keys cost
/// more; home-row letters are cheapest.
pub fn chord_cost(chord: &str) -> u32 {
    let mut cost = 0u32;
    for part in tokens(chord).iter().map(|part| part.as_str()) {
        cost += match part {
            "ctrl" | "alt" => 3,
            "shift" => 1,
            "super" | "meta" | "cmd" | "win" => 4,
            "a" | "s" | "d" | "f" | "g" | "h" | "j" | "k" | "l" | ";" => 1,
            "q" | "w" | "e" | "r" | "t" | "y" | "u" | "i" | "o" | "p" => 2,
            "z" | "x" | "c" | "v" | "b" | "n" | "m" => 3,
            "esc" | "enter" | "tab" | "space" | "backspace" => 2,
            _ if part.starts_with('f') && part[1..].chars().all(|c| c.is_ascii_digit()) => 2,
            _ if part.len() == 1 && part.chars().next().is_some_and(|c| c.is_ascii_digit()) => 3,
            _ => 4,
        };
    }
    cost
}

/// Suggest the cheapest candidate chord that neither collides with
/// nor shadows (or is shadowed by) any existing binding. Ties break
/// lexicographically for determinism.
pub fn suggest(bindings: &[Binding], candidates: &[&str]) -> Option<String> {
    let mut best: Option<(u32, String)> = None;
    for candidate in candidates {
        let chord = normalize(candidate);
        if chord.is_empty() {
            continue;
        }
        let blocked = bindings.iter().any(|binding| {
            binding.chord == chord
                || is_prefix(&binding.chord, &chord)
                || is_prefix(&chord, &binding.chord)
        });
        if blocked {
            continue;
        }
        let cost = chord_cost(&chord);
        let better = match &best {
            None => true,
            Some((best_cost, best_chord)) => {
                cost < *best_cost || (cost == *best_cost && chord < *best_chord)
            }
        };
        if better {
            best = Some((cost, chord));
        }
    }
    best.map(|(_, chord)| chord)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bindings() -> Vec<Binding> {
        vec![
            Binding::new("save", "Ctrl+S"),
            Binding::new("save-copy", "s+ctrl"),
            Binding::new("chord-k", "ctrl+k"),
            Binding::new("chord-k-s", "ctrl+k s"),
        ]
    }

    #[test]
    fn normalization_unifies_spellings() {
        assert_eq!(normalize("K + CTRL"), "ctrl+k");
        assert_eq!(normalize("shift+ctrl+p"), "ctrl+shift+p");
        assert_eq!(Binding::new("x", "Ctrl+K").chord, "ctrl+k");
    }

    #[test]
    fn conflicts_and_shadows_are_found() {
        let bindings = bindings();
        let conflicts = find_conflicts(&bindings);
        assert_eq!(
            conflicts,
            vec![("save".to_string(), "save-copy".to_string())]
        );
        let shadows = find_shadows(&bindings);
        assert_eq!(
            shadows,
            vec![("chord-k".to_string(), "chord-k-s".to_string())]
        );
    }

    #[test]
    fn suggestion_skips_blocked_and_prefers_cheap() {
        let existing = vec![
            Binding::new("save", "ctrl+s"),
            Binding::new("quit", "ctrl+q"),
        ];
        // ctrl+s taken; ctrl+shift+s costs more than ctrl+e.
        let chosen = suggest(&existing, &["ctrl+s", "ctrl+shift+s", "ctrl+e"]).unwrap();
        assert_eq!(chosen, "ctrl+e");
        // A candidate that shadows an existing chord is blocked.
        let existing2 = vec![Binding::new("deep", "ctrl+k s")];
        assert_eq!(suggest(&existing2, &["ctrl+k"]), None);
    }

    #[test]
    fn cost_orders_home_row_below_number_row() {
        assert!(chord_cost("ctrl+a") < chord_cost("ctrl+1"));
        assert!(chord_cost("a") < chord_cost("ctrl+alt+shift+a"));
    }
}
