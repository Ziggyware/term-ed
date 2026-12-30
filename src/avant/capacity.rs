//! AV-68 — Capacity & Deadline Whittler.
//!
//! A backlog with deadlines is a packing problem: whole tasks, finite
//! minutes per day, some will miss. This core whittles tasks into days
//! earliest-deadline-first (priority breaks ties), placing each task
//! whole inside the first day with room, and reports honestly what
//! lands late and what does not fit the horizon at all. Capacities are
//! per-day minute budgets the host supplies (weekends included), so the
//! plan reflects the user's real calendar rather than a weekday fiction.
//!
//! This is **not** DAG planning (in flight): dependencies are the host's
//! to encode in deadlines/priorities; this solves packing under capacity.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkTask {
    pub id: String,
    pub minutes: u32,
    /// Day index (0-based from plan start) by which it should finish.
    pub deadline_day: usize,
    /// Lower is more urgent.
    pub priority: u8,
}

impl WorkTask {
    pub fn new(id: impl Into<String>, minutes: u32, deadline_day: usize, priority: u8) -> Self {
        Self {
            id: id.into(),
            minutes,
            deadline_day,
            priority,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduledTask {
    pub id: String,
    pub day: usize,
    pub start_minute: u32,
    pub end_minute: u32,
    pub late: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CapacityPlan {
    /// Scheduled tasks in day/start order.
    pub scheduled: Vec<ScheduledTask>,
    /// Task ids that fit nowhere in the horizon.
    pub unscheduled: Vec<String>,
    /// Task ids scheduled after their deadline.
    pub late: Vec<String>,
}

/// Pack `tasks` into per-day `capacities` (minutes per day).
pub fn plan(tasks: &[WorkTask], capacities: &[u64]) -> CapacityPlan {
    let mut order: Vec<&WorkTask> = tasks.iter().collect();
    order.sort_by(|a, b| {
        a.deadline_day
            .cmp(&b.deadline_day)
            .then_with(|| a.priority.cmp(&b.priority))
            .then_with(|| b.minutes.cmp(&a.minutes))
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut remaining: Vec<u64> = capacities.to_vec();
    let mut used: Vec<u32> = vec![0; capacities.len()];
    let mut scheduled: Vec<ScheduledTask> = Vec::new();
    let mut unscheduled: Vec<String> = Vec::new();
    for task in order {
        let minutes = u64::from(task.minutes);
        let slot = remaining.iter().position(|room| *room >= minutes);
        match slot {
            Some(day) => {
                let start = used[day];
                let end = start.saturating_add(task.minutes);
                remaining[day] -= minutes;
                used[day] = end;
                scheduled.push(ScheduledTask {
                    id: task.id.clone(),
                    day,
                    start_minute: start,
                    end_minute: end,
                    late: day > task.deadline_day,
                });
            }
            None => unscheduled.push(task.id.clone()),
        }
    }
    scheduled.sort_by(|a, b| {
        a.day
            .cmp(&b.day)
            .then_with(|| a.start_minute.cmp(&b.start_minute))
            .then_with(|| a.id.cmp(&b.id))
    });
    let late: Vec<String> = scheduled
        .iter()
        .filter(|s| s.late)
        .map(|s| s.id.clone())
        .collect();
    CapacityPlan {
        scheduled,
        unscheduled,
        late,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earliest_deadline_packs_first_and_reports_lateness() {
        let tasks = vec![
            WorkTask::new("late-task", 60, 0, 1),
            WorkTask::new("early-task", 60, 0, 0),
            WorkTask::new("roomy", 30, 5, 9),
        ];
        let plan = plan(&tasks, &[60, 60]);
        assert_eq!(plan.scheduled.len(), 2); // roomy is unscheduled below
        assert_eq!(plan.scheduled[0].id, "early-task");
        assert!(!plan.scheduled[0].late);
        // Day 0 went to early-task and day 1 to late-task, leaving no
        // room anywhere for "roomy" inside the horizon.
        assert_eq!(plan.unscheduled, vec!["roomy"]);
        assert_eq!(plan.late, vec!["late-task"]);
        assert_eq!(plan.scheduled[1].day, 1);
    }

    #[test]
    fn tasks_that_fit_nowhere_are_unscheduled_not_dropped() {
        let tasks = vec![WorkTask::new("huge", 500, 0, 0)];
        let plan = plan(&tasks, &[60, 60]);
        assert!(plan.scheduled.is_empty());
        assert_eq!(plan.unscheduled, vec!["huge"]);
        assert!(plan.late.is_empty());
    }

    #[test]
    fn zero_minute_tasks_and_empty_horizons_are_safe() {
        let tasks = vec![WorkTask::new("ping", 0, 0, 0)];
        let with_room = plan(&tasks, &[0]);
        assert_eq!(with_room.scheduled.len(), 1);
        let no_days = plan(&tasks, &[]);
        assert_eq!(no_days.unscheduled, vec!["ping"]);
    }

    #[test]
    fn priority_breaks_deadline_ties() {
        let tasks = vec![
            WorkTask::new("low", 30, 2, 9),
            WorkTask::new("high", 30, 2, 1),
        ];
        let plan = plan(&tasks, &[30, 30, 30]);
        assert_eq!(plan.scheduled[0].id, "high");
        assert_eq!(plan.scheduled[0].day, 0);
    }
}
