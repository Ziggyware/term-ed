//! AV-19 — Presence Ghosts (ambient multi-human awareness).
//!
//! When several people — and agents acting for them — share a
//! workspace, each participant leaves a *ghost*: a lightweight,
//! expiring record of who is where, on which file and line, doing
//! what. Ghosts fade automatically when heartbeats stop, so the
//! roster always reflects the living room, not the guest book. In
//! the editor these render as margin marks beside collaborators'
//! cursors (the AV-18 lanes decide who may write; ghosts decide who
//! is *near*).
//!
//! This is **not** agent delegation (A2A task handoff): ghosts are
//! ephemeral human presence, closer to breath than to work orders.

#[derive(Clone, Debug, PartialEq)]
pub struct Ghost {
    pub who: String,
    pub file: String,
    pub line: u32,
    /// Short intent label, e.g. "reviewing parser".
    pub intent: String,
    pub last_seen_day: u64,
    /// Monotone heartbeat counter supplied by the host clock.
    pub heartbeat: u64,
}

impl Ghost {
    pub fn new(
        who: impl Into<String>,
        file: impl Into<String>,
        line: u32,
        intent: impl Into<String>,
        heartbeat: u64,
    ) -> Self {
        Self {
            who: who.into(),
            file: file.into(),
            line,
            intent: intent.into(),
            last_seen_day: 0,
            heartbeat,
        }
    }

    /// Seconds since this ghost was last seen, saturating at 0.
    pub fn age(&self, now: u64) -> u64 {
        now.saturating_sub(self.heartbeat)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Presence {
    ghosts: Vec<Ghost>,
}

impl Presence {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a heartbeat; an existing ghost for the same participant
    /// moves to the new location instead of duplicating.
    pub fn heartbeat(&mut self, ghost: Ghost) {
        if let Some(existing) = self.ghosts.iter_mut().find(|g| g.who == ghost.who) {
            *existing = ghost;
        } else {
            self.ghosts.push(ghost);
        }
    }

    pub fn leave(&mut self, who: &str) {
        self.ghosts.retain(|g| g.who != who);
    }

    /// Live ghosts as of `now`: heartbeats no older than `ttl`
    /// seconds, sorted by participant name for stable display.
    pub fn roster(&self, now: u64, ttl: u64) -> Vec<Ghost> {
        let mut live: Vec<Ghost> = self
            .ghosts
            .iter()
            .filter(|g| g.age(now) <= ttl)
            .cloned()
            .collect();
        live.sort_by(|a, b| a.who.cmp(&b.who));
        live
    }

    /// Drop ghosts whose heartbeat is older than `ttl`; returns how
    /// many faded.
    pub fn expire(&mut self, now: u64, ttl: u64) -> usize {
        let before = self.ghosts.len();
        self.ghosts.retain(|g| g.age(now) <= ttl);
        before - self.ghosts.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heartbeat_moves_existing_ghost() {
        let mut presence = Presence::new();
        presence.heartbeat(Ghost::new("ada", "src/a.rs", 10, "editing", 100));
        presence.heartbeat(Ghost::new("ada", "src/b.rs", 42, "reviewing", 110));
        let roster = presence.roster(110, 60);
        assert_eq!(roster.len(), 1);
        assert_eq!(roster[0].file, "src/b.rs");
        assert_eq!(roster[0].line, 42);
    }

    #[test]
    fn stale_ghosts_fade_from_the_roster() {
        let mut presence = Presence::new();
        presence.heartbeat(Ghost::new("ada", "src/a.rs", 1, "editing", 100));
        presence.heartbeat(Ghost::new("grace", "src/g.rs", 2, "reading", 160));
        let roster = presence.roster(170, 60);
        assert_eq!(roster.len(), 1);
        assert_eq!(roster[0].who, "grace");
        assert_eq!(presence.expire(170, 60), 1);
        assert_eq!(presence.roster(170, 60).len(), 1);
    }

    #[test]
    fn leaving_removes_the_ghost() {
        let mut presence = Presence::new();
        presence.heartbeat(Ghost::new("ada", "src/a.rs", 1, "editing", 100));
        presence.leave("ada");
        assert!(presence.roster(100, 60).is_empty());
    }
}
