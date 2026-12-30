//! AV-05 — Opportunistic Dreaming (idle consolidation).
//!
//! While the device is idle — Termux on a charger, laptop lid open
//! overnight — termed "dreams": it replays recent episodes, mines the
//! step sequences that keep recurring, and distils them into candidate
//! reusable skills. Episodes older than a season are not deleted by
//! dreaming, but they are reported as decayed so the host can prune
//! them. Dreaming is budgeted by idle time and (via
//! [`crate::avant::energy`]) by joules: it never runs when the battery
//! cannot afford it.
//!
//! This is **not** adaptive context compaction (shrinking one context
//! window) and **not** persistent conversations (storing transcripts):
//! dreaming transforms lived experience into new *procedures*.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Episode {
    /// Tool/step names in execution order, e.g. `["search", "read_file"]`.
    pub actions: Vec<String>,
    pub day: u64,
    /// Energy the episode cost, in arbitrary joule-like units.
    pub energy: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DreamSkill {
    pub name: String,
    pub sequence: Vec<String>,
    /// Number of episodes containing the sequence at least once.
    pub support: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DreamReport {
    /// Recurring sequences, most-supported first.
    pub skills: Vec<DreamSkill>,
    /// Episodes older than [`STALE_AFTER_DAYS`] (prune candidates).
    pub decayed: usize,
    /// Episodes still within their season.
    pub kept: usize,
    /// Total remembered energy across distinct episodes.
    pub energy_replayed: f32,
}

pub const STALE_AFTER_DAYS: u64 = 90;
pub const MIN_SEQUENCE: usize = 2;
pub const MAX_SEQUENCE: usize = 3;

/// Mine recurring contiguous action sequences of length 2..=3 that
/// appear in at least `min_support` distinct episodes.
pub fn mine_skills(episodes: &[Episode], min_support: usize) -> Vec<DreamSkill> {
    let mut counts: BTreeMap<Vec<String>, usize> = BTreeMap::new();
    for episode in episodes {
        let mut seen_here: Vec<Vec<String>> = Vec::new();
        for window in MIN_SEQUENCE..=MAX_SEQUENCE {
            if episode.actions.len() < window {
                continue;
            }
            for slice in episode.actions.windows(window) {
                let sequence: Vec<String> = slice.to_vec();
                if !seen_here.contains(&sequence) {
                    seen_here.push(sequence);
                }
            }
        }
        for sequence in seen_here {
            *counts.entry(sequence).or_insert(0) += 1;
        }
    }
    let mut skills: Vec<DreamSkill> = counts
        .into_iter()
        .filter(|(_, support)| *support >= min_support.max(1))
        .map(|(sequence, support)| {
            let name = sequence.join(" → ");
            DreamSkill {
                name,
                sequence,
                support,
            }
        })
        .collect();
    skills.sort_by(|a, b| {
        b.support
            .cmp(&a.support)
            .then_with(|| b.sequence.len().cmp(&a.sequence.len()))
            .then_with(|| a.name.cmp(&b.name))
    });
    skills
}

/// One dreaming pass over `episodes` as of `today`. Pure: the host
/// decides whether to persist the mined skills and prune the decayed.
pub fn dream(episodes: &[Episode], today: u64, min_support: usize) -> DreamReport {
    let decayed = episodes
        .iter()
        .filter(|e| today.saturating_sub(e.day) > STALE_AFTER_DAYS)
        .count();
    DreamReport {
        skills: mine_skills(episodes, min_support),
        decayed,
        kept: episodes.len() - decayed,
        energy_replayed: episodes.iter().map(|e| e.energy).sum(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn episode(actions: &[&str], day: u64) -> Episode {
        Episode {
            actions: actions.iter().map(|a| a.to_string()).collect(),
            day,
            energy: 2.0,
        }
    }

    #[test]
    fn recurring_sequences_become_skills() {
        let episodes = vec![
            episode(&["search", "read_file", "edit"], 10),
            episode(&["search", "read_file", "edit"], 11),
            episode(&["search", "read_file", "run_tests"], 12),
            episode(&["open", "type"], 12),
        ];
        let report = dream(&episodes, 12, 2);
        // ("search","read_file") has support 3; the 3-grams have 2.
        assert_eq!(report.skills[0].sequence, vec!["search", "read_file"]);
        assert_eq!(report.skills[0].support, 3);
        assert!(report.skills.iter().any(|s| s.sequence.len() == 3));
        assert!(
            !report
                .skills
                .iter()
                .any(|s| s.sequence == vec!["open", "type"])
        );
        assert_eq!(report.decayed, 0);
        assert_eq!(report.kept, 4);
    }

    #[test]
    fn stale_episodes_are_reported_as_decayed() {
        let episodes = vec![episode(&["a", "b"], 0), episode(&["a", "b"], 200)];
        let report = dream(&episodes, 200, 2);
        assert_eq!(report.decayed, 1);
        assert_eq!(report.kept, 1);
        assert!((report.energy_replayed - 4.0).abs() < 1e-4);
    }

    #[test]
    fn support_is_counted_once_per_episode() {
        let episodes = vec![
            episode(&["search", "read_file", "search", "read_file"], 1),
            episode(&["search", "read_file"], 1),
        ];
        let skills = mine_skills(&episodes, 2);
        let pair = skills
            .iter()
            .find(|s| s.sequence == vec!["search", "read_file"])
            .unwrap();
        assert_eq!(pair.support, 2);
    }
}
