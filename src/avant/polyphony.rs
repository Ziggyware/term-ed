//! AV-18 — Polyphonic Lane Assignment (many writers, one score).
//!
//! A user editing, an agent fixing tests and a refactor pass running
//! concurrently will collide if they all reach for the same scope.
//! Polyphony assigns each writer a *lane* — melody (the human),
//! harmony (assistants working alongside), bass (broad refactors) or
//! percussion (mechanical sweeps) — and treats overlapping scopes
//! between lanes as musical dissonance: detectable, reportable, and
//! resolvable by lane priority. The melody always has the right of
//! way; nobody overwrites the soloist.
//!
//! This is **not** scoped permissions (an authorisation concept):
//! lanes coordinate *simultaneous* writers cooperatively, like parts
//! in a score, rather than deciding who is allowed in at all.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Lane {
    /// The human. Highest priority (rank 0).
    Melody,
    /// Assistants working alongside the human.
    Harmony,
    /// Broad, structural refactors.
    Bass,
    /// Mechanical sweeps (formatting, renames everywhere).
    Percussion,
}

impl Lane {
    /// Lower wins a scope dispute.
    pub fn rank(self) -> u8 {
        match self {
            Lane::Melody => 0,
            Lane::Harmony => 1,
            Lane::Bass => 2,
            Lane::Percussion => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Lane::Melody => "melody",
            Lane::Harmony => "harmony",
            Lane::Bass => "bass",
            Lane::Percussion => "percussion",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Voice {
    pub id: String,
    pub lane: Lane,
    /// File path or directory prefix this voice intends to write.
    pub scope: String,
    /// What this voice is doing, in human words.
    pub intent: String,
}

impl Voice {
    pub fn new(
        id: impl Into<String>,
        lane: Lane,
        scope: impl Into<String>,
        intent: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            lane,
            scope: scope.into(),
            intent: intent.into(),
        }
    }
}

/// Two scopes overlap when equal or one is a directory prefix of the
/// other (`src` vs `src/editor.rs` collide; `src` vs `src2` do not).
pub fn scopes_overlap(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (shorter, longer) = if a.len() < b.len() { (a, b) } else { (b, a) };
    longer.starts_with(shorter) && longer[shorter.len()..].starts_with('/')
}

/// Every pair of voices whose scopes overlap, as (lower-id, higher-id)
/// pairs sorted for stable reporting.
pub fn collisions(voices: &[Voice]) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for i in 0..voices.len() {
        for j in (i + 1)..voices.len() {
            if scopes_overlap(&voices[i].scope, &voices[j].scope) {
                let mut pair = (voices[i].id.clone(), voices[j].id.clone());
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

/// May `candidate` join the ensemble on its scope? Blocked only by an
/// equal-or-higher-priority voice already there (the melody is never
/// blocked; harmony waits for melody, bass waits for both).
pub fn assignable(candidate: &Voice, existing: &[Voice]) -> bool {
    !existing.iter().any(|voice| {
        voice.id != candidate.id
            && scopes_overlap(&voice.scope, &candidate.scope)
            && voice.lane.rank() <= candidate.lane.rank()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ensemble() -> Vec<Voice> {
        vec![
            Voice::new("human", Lane::Melody, "src/editor.rs", "typing a feature"),
            Voice::new(
                "agent-tests",
                Lane::Harmony,
                "tests/editor.rs",
                "adding tests",
            ),
            Voice::new("refactor", Lane::Bass, "src", "renaming modules"),
        ]
    }

    #[test]
    fn directory_scopes_collide_but_siblings_do_not() {
        assert!(scopes_overlap("src", "src/editor.rs"));
        assert!(scopes_overlap("src/editor.rs", "src"));
        assert!(!scopes_overlap("src", "src2"));
        assert!(!scopes_overlap("src/editor.rs", "tests/editor.rs"));
    }

    #[test]
    fn collisions_finds_the_dissonant_pair() {
        let pairs = collisions(&ensemble());
        assert_eq!(pairs, vec![("human".to_string(), "refactor".to_string())]);
    }

    #[test]
    fn melody_is_never_blocked_but_bass_waits() {
        let voices = ensemble();
        let human = voices[0].clone();
        assert!(assignable(&human, &voices[1..]));
        let bass = Voice::new("late-bass", Lane::Bass, "src/editor.rs", "sweep");
        assert!(!assignable(&bass, &voices));
        let harmony = Voice::new("helper", Lane::Harmony, "docs/notes.md", "documenting");
        assert!(assignable(&harmony, &voices));
    }
}
