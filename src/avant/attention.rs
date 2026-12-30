//! AV-07 — Interruption Thermostat, and AV-08 — Flow-State Guard.
//!
//! Agents love to interrupt. The thermostat is a small thermal model
//! of the user's attention: notices have urgency, the user's current
//! activity has a tolerance, and anything below tolerance is held and
//! later released as a coalesced digest instead of a stream of pings.
//!
//! The flow-state guard is its sensor: from inter-keystroke intervals
//! alone it classifies the user as in deep flow, steady, hesitant or
//! away, and deep flow suppresses everything except genuine urgency.
//! Together they make a phone-first editor calm to use beside an
//! ambitious agent.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    DeepTyping,
    Reading,
    Idle,
    Away,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Urgency {
    Ambient,
    Normal,
    Urgent,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub kind: String,
    pub urgency: Urgency,
    pub text: String,
}

impl Notice {
    pub fn new(kind: impl Into<String>, urgency: Urgency, text: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            urgency,
            text: text.into(),
        }
    }
}

/// Minimum [`Urgency`] released per activity. Urgent breaks through
/// everywhere except `Away` queues it like everything else.
fn tolerance(activity: Activity) -> Urgency {
    match activity {
        Activity::DeepTyping => Urgency::Urgent,
        Activity::Reading => Urgency::Normal,
        Activity::Idle | Activity::Away => Urgency::Ambient,
    }
}

#[derive(Clone, Debug, Default)]
pub struct Thermostat {
    queued: Vec<Notice>,
}

impl Thermostat {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, notice: Notice) {
        self.queued.push(notice);
    }

    pub fn queued_len(&self) -> usize {
        self.queued.len()
    }

    /// Release every queued notice the current activity tolerates, in
    /// arrival order. Held notices stay queued for a calmer moment.
    pub fn release(&mut self, activity: Activity) -> Vec<Notice> {
        let floor = tolerance(activity);
        let mut held: Vec<Notice> = Vec::new();
        let mut released: Vec<Notice> = Vec::new();
        for notice in self.queued.drain(..) {
            let passes = match activity {
                // While away, nothing is shown — but the digest below
                // still summarises what accumulated.
                Activity::Away => false,
                _ => notice.urgency >= floor,
            };
            if passes {
                released.push(notice);
            } else {
                held.push(notice);
            }
        }
        self.queued = held;
        released
    }

    /// One-line-per-kind summary of what is currently held, ready to
    /// present as a single quiet digest when the user resurfaces.
    pub fn digest(&self) -> Vec<String> {
        let mut kinds: Vec<String> = Vec::new();
        for notice in &self.queued {
            if !kinds.contains(&notice.kind) {
                kinds.push(notice.kind.clone());
            }
        }
        kinds.sort();
        kinds
            .into_iter()
            .map(|kind| {
                let count = self.queued.iter().filter(|n| n.kind == kind).count();
                if count == 1 {
                    kind
                } else {
                    format!("{kind} ×{count}")
                }
            })
            .collect()
    }
}

// ---------------------------------------------------------------------
// AV-08 — Flow-State Guard

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowState {
    DeepFlow,
    Steady,
    Hesitant,
    Away,
}

/// Classify typing rhythm from successive inter-keystroke intervals
/// (milliseconds). Deep flow = fast *and* steady (low coefficient of
/// variation). Long final gaps mean the user walked away.
pub fn classify_flow(intervals_ms: &[u64]) -> FlowState {
    let Some(last) = intervals_ms.last() else {
        return FlowState::Away;
    };
    if *last >= 5_000 {
        return FlowState::Away;
    }
    if intervals_ms.len() < 4 {
        return FlowState::Steady;
    }
    let n = intervals_ms.len() as f32;
    let mean = intervals_ms.iter().map(|v| *v as f32).sum::<f32>() / n;
    if mean <= 0.0 {
        return FlowState::Away;
    }
    let variance = intervals_ms
        .iter()
        .map(|v| (*v as f32 - mean).powi(2))
        .sum::<f32>()
        / n;
    let cv = variance.sqrt() / mean;
    if mean < 400.0 && cv < 0.6 {
        FlowState::DeepFlow
    } else if cv >= 0.9 {
        FlowState::Hesitant
    } else if mean < 1_500.0 {
        FlowState::Steady
    } else {
        FlowState::Away
    }
}

/// Deep flow is sacred: only Urgent notices (AV-07) may break it.
pub fn flow_allows_interrupt(state: FlowState, urgency: Urgency) -> bool {
    match state {
        FlowState::DeepFlow => urgency == Urgency::Urgent,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thermostat_holds_ambient_during_deep_typing() {
        let mut t = Thermostat::new();
        t.push(Notice::new("build", Urgency::Ambient, "build passed"));
        t.push(Notice::new(
            "agent",
            Urgency::Normal,
            "agent finished a step",
        ));
        t.push(Notice::new("security", Urgency::Urgent, "approval needed"));
        let released = t.release(Activity::DeepTyping);
        assert_eq!(released.len(), 1);
        assert_eq!(released[0].kind, "security");
        assert_eq!(t.queued_len(), 2);

        let released = t.release(Activity::Reading);
        assert_eq!(released.len(), 1); // Normal passes while reading
        let released = t.release(Activity::Idle);
        assert_eq!(released.len(), 1); // Ambient finally flushes
    }

    #[test]
    fn digest_coalesces_held_kinds() {
        let mut t = Thermostat::new();
        t.push(Notice::new("build", Urgency::Ambient, "one"));
        t.push(Notice::new("build", Urgency::Ambient, "two"));
        t.push(Notice::new("lsp", Urgency::Ambient, "three"));
        let _ = t.release(Activity::DeepTyping);
        assert_eq!(t.digest(), vec!["build ×2".to_string(), "lsp".to_string()]);
    }

    #[test]
    fn flow_classification_reads_rhythm() {
        assert_eq!(classify_flow(&[]), FlowState::Away);
        assert_eq!(
            classify_flow(&[100, 110, 95, 105, 100]),
            FlowState::DeepFlow
        );
        assert_eq!(classify_flow(&[900, 1100, 800, 1000]), FlowState::Steady);
        assert_eq!(
            classify_flow(&[100, 900, 120, 1400, 90]),
            FlowState::Hesitant
        );
        assert_eq!(classify_flow(&[100, 100, 100, 9_000]), FlowState::Away);
    }

    #[test]
    fn deep_flow_admits_only_urgent() {
        assert!(!flow_allows_interrupt(FlowState::DeepFlow, Urgency::Normal));
        assert!(flow_allows_interrupt(FlowState::DeepFlow, Urgency::Urgent));
        assert!(flow_allows_interrupt(FlowState::Hesitant, Urgency::Ambient));
    }
}
