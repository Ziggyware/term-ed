//! AV-16 — Energy-Aware Choreography (the editor respects the body).
//!
//! termed is at home on phones (Termux, Blink) where the binding
//! constraint is physics: battery charge and thermal headroom. Every
//! deferrable job carries an estimated energy cost; a choreography
//! pass against the live power state decides what runs now and what
//! waits for a charger or a cooler moment. Urgent and non-deferrable
//! work always runs — the battery budget governs only work that can
//! honestly wait (index rebuilds, dreaming passes, background
//! analysis). Plugged-in devices get a budget so large it is
//! effectively "now", throttled only by heat.
//!
//! This is **not** model routing (in flight), which picks models:
//! choreography picks *moments*, based on the device's body.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thermal {
    Cool,
    Warm,
    Hot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Power {
    /// 0..=100.
    pub battery_pct: u32,
    pub plugged: bool,
    pub thermal: Thermal,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub id: String,
    /// Estimated energy cost, in joule-like units.
    pub joules: f32,
    /// May wait for a better power window.
    pub deferrable: bool,
    /// Must run regardless of budget (user is waiting on it).
    pub urgent: bool,
}

impl Job {
    pub fn new(id: impl Into<String>, joules: f32, deferrable: bool, urgent: bool) -> Self {
        Self {
            id: id.into(),
            joules: joules.max(0.0),
            deferrable,
            urgent,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choreography {
    pub run_now: Vec<String>,
    pub deferred: Vec<String>,
    /// Energy budget this pass spent from, in the same units as jobs.
    pub budget_joules: f32,
}

/// Energy available for deferrable work right now.
pub fn budget(power: &Power) -> f32 {
    let thermal_factor = match power.thermal {
        Thermal::Cool => 1.0,
        Thermal::Warm => 0.6,
        Thermal::Hot => 0.25,
    };
    if power.plugged {
        10_000.0 * thermal_factor
    } else {
        power.battery_pct.min(100) as f32 * 40.0 * thermal_factor
    }
}

/// Split `jobs` (in priority order) into run-now vs deferred.
/// Urgent and non-deferrable jobs always run and always spend;
/// deferrable jobs run only while budget remains.
pub fn choreograph(jobs: &[Job], power: &Power) -> Choreography {
    let mut remaining = budget(power);
    let total_budget = remaining;
    let mut run_now: Vec<String> = Vec::new();
    let mut deferred: Vec<String> = Vec::new();
    for job in jobs {
        if job.urgent || !job.deferrable {
            run_now.push(job.id.clone());
            remaining -= job.joules;
        } else if job.joules <= remaining {
            run_now.push(job.id.clone());
            remaining -= job.joules;
        } else {
            deferred.push(job.id.clone());
        }
    }
    Choreography {
        run_now,
        deferred,
        budget_joules: total_budget,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn power(pct: u32, plugged: bool, thermal: Thermal) -> Power {
        Power {
            battery_pct: pct,
            plugged,
            thermal,
        }
    }

    #[test]
    fn low_battery_defers_background_work_but_never_urgent_work() {
        let jobs = vec![
            Job::new("rebuild-index", 3_000.0, true, false),
            Job::new("user-save", 50.0, false, true),
            Job::new("dream-pass", 500.0, true, false),
        ];
        let result = choreograph(&jobs, &power(10, false, Thermal::Cool));
        // Budget = 10% * 40 = 400.
        assert_eq!(result.run_now, vec!["user-save".to_string()]);
        assert_eq!(
            result.deferred,
            vec!["rebuild-index".to_string(), "dream-pass".to_string()]
        );
    }

    #[test]
    fn plugged_in_and_cool_runs_everything() {
        let jobs = vec![
            Job::new("rebuild-index", 3_000.0, true, false),
            Job::new("dream-pass", 500.0, true, false),
        ];
        let result = choreograph(&jobs, &power(10, true, Thermal::Cool));
        assert!(result.deferred.is_empty());
        assert_eq!(result.run_now.len(), 2);
    }

    #[test]
    fn heat_throttles_the_budget() {
        assert!(budget(&power(100, false, Thermal::Hot)) < budget(&power(100, false, Thermal::Warm)));
        assert!(budget(&power(100, false, Thermal::Warm)) < budget(&power(100, false, Thermal::Cool)));
    }
}
