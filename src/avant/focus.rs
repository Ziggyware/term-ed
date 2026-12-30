//! AV-54 — Focus Sprint (user-owned timeboxes).
//!
//! The editor already protects flow from the *agent* (AV-07/08);
//! this protects the *user's own plan* from drift. A sprint is a
//! named task cut into work/break cycles: the state machine tracks
//! phase and elapsed logical minutes, rolls across phase boundaries
//! when time advances, parks distractions verbatim (capture now,
//! judge later), and reports completed cycles. There is no wall
//! clock and no nagging — the host ticks it, the user drives it.
//!
//! This is **not** the flow-state guard (AV-08 reads typing rhythm
//! passively): a sprint is an explicit contract the user set.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Work,
    Break,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SprintEvent {
    BreakStarted { cycle: u32 },
    WorkStarted { cycle: u32 },
    SprintComplete,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FocusSprint {
    pub task: String,
    pub work_mins: u32,
    pub break_mins: u32,
    pub total_cycles: u32,
    /// 1-based current cycle.
    pub cycle: u32,
    pub phase: Phase,
    pub elapsed_in_phase: u32,
    pub distractions: Vec<String>,
}

impl FocusSprint {
    /// `work_mins` clamped to 1..=480, `break_mins` to 0..=120,
    /// `total_cycles` to 1..=24.
    pub fn new(
        task: impl Into<String>,
        work_mins: u32,
        break_mins: u32,
        total_cycles: u32,
    ) -> Self {
        Self {
            task: task.into(),
            work_mins: work_mins.clamp(1, 480),
            break_mins: break_mins.min(120),
            total_cycles: total_cycles.clamp(1, 24),
            cycle: 1,
            phase: Phase::Work,
            elapsed_in_phase: 0,
            distractions: Vec::new(),
        }
    }

    pub fn classic(task: impl Into<String>) -> Self {
        Self::new(task, 25, 5, 4)
    }

    fn phase_total(&self) -> u32 {
        match self.phase {
            Phase::Work => self.work_mins,
            Phase::Break => self.break_mins,
            Phase::Done => 0,
        }
    }

    /// Minutes left in the current phase (0 when done).
    pub fn remaining(&self) -> u32 {
        self.phase_total().saturating_sub(self.elapsed_in_phase)
    }

    pub fn is_done(&self) -> bool {
        self.phase == Phase::Done
    }

    /// Whole work cycles finished so far.
    pub fn completed_cycles(&self) -> u32 {
        match self.phase {
            Phase::Done => self.total_cycles,
            Phase::Work => self.cycle - 1,
            Phase::Break => self.cycle,
        }
    }

    /// Advance logical time, rolling across as many phase boundaries
    /// as the minutes cover. Returns the transitions that occurred.
    pub fn tick(&mut self, minutes: u32) -> Vec<SprintEvent> {
        let mut events = Vec::new();
        let mut left = minutes;
        while left > 0 {
            if self.is_done() {
                break;
            }
            let room = self.remaining();
            if room == 0 {
                // Zero-length phase (break_mins == 0): roll straight on.
                self.roll_phase(&mut events);
                continue;
            }
            let step = left.min(room);
            self.elapsed_in_phase += step;
            left -= step;
            if self.elapsed_in_phase >= self.phase_total() {
                self.roll_phase(&mut events);
            }
        }
        events
    }

    fn roll_phase(&mut self, events: &mut Vec<SprintEvent>) {
        match self.phase {
            Phase::Work => {
                if self.cycle >= self.total_cycles {
                    self.phase = Phase::Done;
                    self.elapsed_in_phase = 0;
                    events.push(SprintEvent::SprintComplete);
                } else if self.break_mins == 0 {
                    self.cycle += 1;
                    self.phase = Phase::Work;
                    self.elapsed_in_phase = 0;
                    events.push(SprintEvent::WorkStarted { cycle: self.cycle });
                } else {
                    self.phase = Phase::Break;
                    self.elapsed_in_phase = 0;
                    events.push(SprintEvent::BreakStarted { cycle: self.cycle });
                }
            }
            Phase::Break => {
                self.cycle += 1;
                self.phase = Phase::Work;
                self.elapsed_in_phase = 0;
                events.push(SprintEvent::WorkStarted { cycle: self.cycle });
            }
            Phase::Done => {}
        }
    }

    /// Park a distraction verbatim (trimmed; duplicates collapse).
    /// Returns the number parked so far.
    pub fn park_distraction(&mut self, text: &str) -> usize {
        let trimmed = text.trim();
        if !trimmed.is_empty() && !self.distractions.iter().any(|d| d == trimmed) {
            self.distractions.push(trimmed.to_string());
        }
        self.distractions.len()
    }

    /// End the sprint now (remaining cycles are forfeited).
    pub fn finish_early(&mut self) {
        self.phase = Phase::Done;
        self.elapsed_in_phase = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_rolls_work_into_break_into_next_cycle() {
        let mut sprint = FocusSprint::new("write tests", 25, 5, 2);
        let events = sprint.tick(25);
        assert_eq!(events, vec![SprintEvent::BreakStarted { cycle: 1 }]);
        assert_eq!(sprint.phase, Phase::Break);
        assert_eq!(sprint.remaining(), 5);
        assert_eq!(sprint.completed_cycles(), 1);

        let events = sprint.tick(10); // 5 break + 5 into cycle 2
        assert_eq!(events, vec![SprintEvent::WorkStarted { cycle: 2 }]);
        assert_eq!(sprint.phase, Phase::Work);
        assert_eq!(sprint.remaining(), 20);

        let events = sprint.tick(20);
        assert_eq!(events, vec![SprintEvent::SprintComplete]);
        assert!(sprint.is_done());
        assert_eq!(sprint.completed_cycles(), 2);
    }

    #[test]
    fn zero_breaks_roll_straight_to_the_next_cycle() {
        let mut sprint = FocusSprint::new("deep work", 10, 0, 2);
        let events = sprint.tick(10);
        assert_eq!(events, vec![SprintEvent::WorkStarted { cycle: 2 }]);
        assert_eq!(sprint.phase, Phase::Work);
        assert_eq!(sprint.remaining(), 10);
    }

    #[test]
    fn one_large_tick_can_cross_the_whole_sprint() {
        let mut sprint = FocusSprint::new("crunch", 10, 5, 2);
        let events = sprint.tick(1_000);
        assert_eq!(
            events,
            vec![
                SprintEvent::BreakStarted { cycle: 1 },
                SprintEvent::WorkStarted { cycle: 2 },
                SprintEvent::SprintComplete,
            ]
        );
        assert!(sprint.is_done());
    }

    #[test]
    fn distractions_are_parked_trimmed_and_once() {
        let mut sprint = FocusSprint::classic("draft");
        assert_eq!(sprint.park_distraction("  check email "), 1);
        assert_eq!(sprint.park_distraction("check email"), 1);
        assert_eq!(sprint.park_distraction("   "), 1);
        assert_eq!(sprint.distractions, vec!["check email".to_string()]);
    }

    #[test]
    fn construction_clamps_to_sane_bounds() {
        let sprint = FocusSprint::new("x", 0, 999, 0);
        assert_eq!(sprint.work_mins, 1);
        assert_eq!(sprint.break_mins, 120);
        assert_eq!(sprint.total_cycles, 1);
    }
}
