//! AV-81 — Agent Face Theatre.
//!
//! Expressive animated characters for the agent and its sub-agents.
//! The host (agent panel) feeds the troupe a [`StageSnapshot`] — a
//! plain-data summary of the transcript tail: what is streaming,
//! which tool is running, where the plan stands, whether a
//! permission card or a notice needs the user's eye, which
//! delegated sub-agents exist, and the latest system status event
//! (starting, waiting for the model, stalled…) — and the troupe answers with one
//! [`Frame`] per character: an expression, an animated face, a prop,
//! and a short cue. Animation is a pure function of the tick the
//! host passes in (seconds), so frames are deterministic and
//! testable; the troupe only remembers transitions between
//! snapshots (tool finished, notice arrived, plan completed) to
//! flash celebrations and worries for a few seconds.
//!
//! This is **not** the neon creatures (`crate::neon`): those are
//! single-glyph mood indicators driven by focus/activity booleans
//! for static chrome. Faces react to *semantics* — thinking vs
//! speaking vs working, successes worth celebrating, errors worth
//! worrying over, plans worth being proud of — and sub-agents get
//! performers of their own.

use std::collections::BTreeMap;

/// What a character is feeling right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expression {
    Idle,
    Thinking,
    Speaking,
    Working,
    Celebrating,
    Worried,
    Alert,
    Sleeping,
    Proud,
}

/// Lead agent vs delegated sub-agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Lead,
    Subagent,
}

/// Tool lifecycle as far as the stage cares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolSnapState {
    #[default]
    Pending,
    Running,
    Done,
    Failed,
}

/// System-level activity the host reports alongside the transcript:
/// the engine warming up, host-side prep, silence while the model
/// thinks, a stall past the first watchdog escalation, or model
/// churn. Held (not a flash) for as long as the status event stands,
/// so the lead's face tracks the system status line in the panel.
/// Sub-agents are unaffected — system status is the lead's domain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemMood {
    /// Agent launching, model starting/downloading/loading.
    Starting,
    /// Host-side prep: scanning the workspace, attaching context,
    /// preparing the request.
    Busy,
    /// Turn sent, nothing streaming yet: waiting for first token.
    Waiting,
    /// Watchdog escalation: silence long past the first token.
    Stalled,
    /// Switching/trying/discovering models.
    Switching,
}

/// The latest tool card on stage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolSnap {
    pub id: String,
    pub kind: String,
    pub state: ToolSnapState,
}

/// Raw health signals for one cast member: command-set outcomes
/// (successful vs failed tool operations) and deadline pressure
/// (fraction of the nearest task budget remaining; 0 = expired).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HealthInputs {
    pub successes: u64,
    pub failures: u64,
    pub deadline_frac: Option<f64>,
}

impl HealthInputs {
    /// Whether any signal is present (readouts show health only then).
    pub fn has_signal(&self) -> bool {
        self.successes + self.failures > 0 || self.deadline_frac.is_some()
    }
}

/// Overall condition band, coloured green / amber / red in the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HealthBand {
    Healthy,
    Degraded,
    Failing,
}

/// Computed agent health: a 0..100 score plus its band.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Health {
    pub score: u32,
    pub band: HealthBand,
}

impl Health {
    pub fn label(&self) -> &'static str {
        match self.band {
            HealthBand::Healthy => "healthy",
            HealthBand::Degraded => "degraded",
            HealthBand::Failing => "failing",
        }
    }

    /// Three-heart meter: one filled heart per third of the score.
    pub fn glyphs(&self) -> &'static str {
        match (self.score + 16) / 33 {
            0 => "♡♡♡",
            1 => "♥♡♡",
            2 => "♥♥♡",
            _ => "♥♥♥",
        }
    }

    /// Compact readout suffix, e.g. `♥♥♥ 82%`.
    pub fn suffix(&self) -> String {
        format!("{} {}%", self.glyphs(), self.score)
    }
}

/// Blend operation outcomes with deadline pressure into a score.
///
/// Outcomes dominate (65%): the success ratio over counted command
/// sets, so partial working (mixed success/failure) lands mid-scale.
/// Deadlines contribute 35% of the nearest budget remaining, or a
/// neutral 100 when no deadline is tracked. An expired deadline
/// caps the score into the failing band; an all-failure history
/// scores 0. No signals at all → 100 healthy (neutral default).
pub fn agent_health(inputs: &HealthInputs) -> Health {
    let total = inputs.successes + inputs.failures;
    let outcome = if total == 0 {
        100.0
    } else {
        100.0 * inputs.successes as f64 / total as f64
    };
    let time = inputs
        .deadline_frac
        .map(|f| f.clamp(0.0, 1.0) * 100.0)
        .unwrap_or(100.0);
    let mut score = (0.65 * outcome + 0.35 * time).round() as u32;
    if matches!(inputs.deadline_frac, Some(f) if f <= 0.0) {
        score = score.min(39);
    }
    let band = if score >= 70 {
        HealthBand::Healthy
    } else if score >= 40 {
        HealthBand::Degraded
    } else {
        HealthBand::Failing
    };
    Health { score, band }
}

/// One delegated sub-agent on stage.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SubSnap {
    pub id: String,
    pub name: String,
    pub state: ToolSnapState,
    pub health: HealthInputs,
}

/// Everything the troupe needs this frame, derived by the host from
/// the transcript. All fields are plain data; `seq` on the notice is
/// a monotonically increasing counter (e.g. the entry index) so new
/// notices are detected exactly once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StageSnapshot {
    pub working: bool,
    pub failed: bool,
    pub thought_streaming: bool,
    pub message_streaming: bool,
    pub tool: Option<ToolSnap>,
    /// (done, total, running step index) of the current plan.
    pub plan: Option<(usize, usize, Option<usize>)>,
    pub awaiting_permission: bool,
    /// (sequence, is_error) of the latest notice.
    pub notice: Option<(u64, bool)>,
    /// Latest system status mood (see [`SystemMood`]), if any.
    pub system: Option<SystemMood>,
    /// Lead agent health signals: tool outcomes + deadline pressure.
    pub lead_health: HealthInputs,
    pub subagents: Vec<SubSnap>,
}

impl StageSnapshot {
    pub fn is_quiet(&self) -> bool {
        !self.working
            && !self.failed
            && !self.thought_streaming
            && !self.message_streaming
            && self.tool.is_none()
            && self.plan.is_none()
            && !self.awaiting_permission
            && self.notice.is_none()
            && self.system.is_none()
            && self.subagents.is_empty()
    }
}

/// One character's rendered state for this tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub name: String,
    pub role: Role,
    pub expression: Expression,
    /// The animated face glyphs, e.g. `(•‿•)`.
    pub face: String,
    /// What they are holding/doing glyph-wise, e.g. `✎` or `?`.
    pub prop: String,
    /// A few words of body language, e.g. `editing… · plan 2/5`.
    pub cue: String,
    /// This character's computed health (score + band).
    pub health: Health,
}

/// The full stage for one tick: the lead, up to three sub-agents,
/// and how many more sub-agents are waiting in the wings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stage {
    pub frames: Vec<Frame>,
    pub extra_subs: usize,
}

/// How long after the triggering transition an emotion lasts.
const CELEBRATE_SECS: f64 = 2.2;
const WORRY_SECS: f64 = 2.5;
const ALERT_SECS: f64 = 1.4;
const PROUD_SECS: f64 = 3.0;
/// Idle this long (and not working) and the lead falls asleep.
const SLEEP_AFTER_SECS: f64 = 25.0;
/// Visible sub-agent performers; the rest collapse into `extra_subs`.
const MAX_VISIBLE_SUBS: usize = 3;

#[derive(Clone, Debug)]
struct Performer {
    id: String,
    name: String,
    present: bool,
    celebrate_until: f64,
    worry_until: f64,
    prev_state: ToolSnapState,
    health: HealthInputs,
}

impl Performer {
    fn emoting(&self, tick: f64) -> bool {
        tick < self.celebrate_until || tick < self.worry_until
    }
}

/// The troupe: one lead performer plus a cast of sub-agents.
#[derive(Clone, Debug)]
pub struct Troupe {
    lead_name: String,
    subs: Vec<Performer>,
    seen_notice: Option<u64>,
    prev_tool: Option<(String, ToolSnapState)>,
    prev_plan_done: Option<usize>,
    celebrate_until: f64,
    worry_until: f64,
    alert_until: f64,
    proud_until: f64,
    last_active: f64,
    primed: bool,
}

impl Default for Troupe {
    fn default() -> Self {
        Self::new("agent")
    }
}

impl Troupe {
    pub fn new(lead_name: impl Into<String>) -> Self {
        Self {
            lead_name: lead_name.into(),
            subs: Vec::new(),
            seen_notice: None,
            prev_tool: None,
            prev_plan_done: None,
            celebrate_until: 0.0,
            worry_until: 0.0,
            alert_until: 0.0,
            proud_until: 0.0,
            last_active: 0.0,
            primed: false,
        }
    }

    /// Forget all transition memory (new chat, agent switch).
    pub fn reset(&mut self) {
        let name = self.lead_name.clone();
        *self = Self::new(name);
    }

    pub fn set_lead_name(&mut self, name: impl Into<String>) {
        self.lead_name = name.into();
    }

    /// Advance the troupe with the host's latest snapshot at `tick`
    /// (seconds, monotonic) and return this tick's stage.
    pub fn sync(&mut self, snap: &StageSnapshot, tick: f64) -> Stage {
        if !self.primed {
            self.primed = true;
            self.last_active = tick;
        }
        // A brand-new stage (new chat cleared the transcript): forget
        // transition memory so reused sequence numbers cannot
        // re-trigger stale emotions.
        if snap.is_quiet() && (self.seen_notice.is_some() || self.prev_tool.is_some()) {
            let name = self.lead_name.clone();
            let saved_active = self.last_active;
            *self = Self::new(name);
            self.primed = true;
            self.last_active = saved_active;
        }

        let tool_running = matches!(
            snap.tool.as_ref().map(|t| t.state),
            Some(ToolSnapState::Running)
        );
        if snap.working
            || snap.thought_streaming
            || snap.message_streaming
            || tool_running
            || snap.system.is_some()
        {
            self.last_active = tick;
        }

        // Tool finish transitions flash an emotion.
        if let Some(tool) = &snap.tool {
            if let Some((prev_id, prev_state)) = &self.prev_tool
                && prev_id == &tool.id
                && *prev_state == ToolSnapState::Running
            {
                match tool.state {
                    ToolSnapState::Done => self.celebrate_until = tick + CELEBRATE_SECS,
                    ToolSnapState::Failed => self.worry_until = tick + WORRY_SECS,
                    _ => {}
                }
            }
            self.prev_tool = Some((tool.id.clone(), tool.state));
        }

        // A fresh notice monopolises the face briefly.
        if let Some((seq, is_error)) = snap.notice
            && self.seen_notice != Some(seq)
        {
            self.seen_notice = Some(seq);
            if is_error {
                self.worry_until = tick + WORRY_SECS;
            } else {
                self.alert_until = tick + ALERT_SECS;
            }
        }

        // Finishing the last plan step earns a proud moment.
        if let Some((done, total, _)) = snap.plan {
            if total > 0 && done >= total && self.prev_plan_done.is_some_and(|prev| prev < total) {
                self.proud_until = tick + PROUD_SECS;
            }
            self.prev_plan_done = Some(done);
        } else {
            self.prev_plan_done = None;
        }

        self.sync_subs(snap, tick);

        let lead = self.lead_frame(snap, tick);
        let mut ordered: Vec<&Performer> = self.subs.iter().collect();
        ordered.sort_by(|a, b| {
            sub_priority(a, tick)
                .cmp(&sub_priority(b, tick))
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        let mut frames = vec![lead];
        let mut extra_subs = 0usize;
        for performer in ordered {
            if frames.len() > MAX_VISIBLE_SUBS {
                extra_subs += 1;
                continue;
            }
            frames.push(sub_frame(performer, tick));
        }
        Stage { frames, extra_subs }
    }

    fn sync_subs(&mut self, snap: &StageSnapshot, tick: f64) {
        let mut present_ids: Vec<&str> = Vec::new();
        for sub in &snap.subagents {
            present_ids.push(sub.id.as_str());
            if let Some(p) = self.subs.iter_mut().find(|p| p.id == sub.id) {
                if p.prev_state == ToolSnapState::Running {
                    match sub.state {
                        ToolSnapState::Done => p.celebrate_until = tick + CELEBRATE_SECS,
                        ToolSnapState::Failed => p.worry_until = tick + WORRY_SECS,
                        _ => {}
                    }
                }
                p.name = sub.name.clone();
                p.present = true;
                p.prev_state = sub.state;
                p.health = sub.health;
            } else {
                self.subs.push(Performer {
                    id: sub.id.clone(),
                    name: sub.name.clone(),
                    present: true,
                    celebrate_until: 0.0,
                    worry_until: 0.0,
                    prev_state: sub.state,
                    health: sub.health,
                });
            }
        }
        for p in &mut self.subs {
            if !present_ids.contains(&p.id.as_str()) {
                p.present = false;
            }
        }
        // Departed sub-agents leave once their exit emotion fades.
        self.subs.retain(|p| p.present || p.emoting(tick));
    }

    fn lead_expression(&self, snap: &StageSnapshot, tick: f64) -> Expression {
        if snap.failed {
            return Expression::Worried;
        }
        if snap.awaiting_permission || tick < self.alert_until {
            return Expression::Alert;
        }
        if tick < self.celebrate_until {
            return Expression::Celebrating;
        }
        if tick < self.worry_until {
            return Expression::Worried;
        }
        if tick < self.proud_until {
            return Expression::Proud;
        }
        // Failing health (outcomes collapsed or a deadline expired)
        // holds a worried face until the signals recover.
        if agent_health(&snap.lead_health).band == HealthBand::Failing {
            return Expression::Worried;
        }
        // System status events, held while they stand — but visible
        // streaming wins: a reply in flight is never "stalled", and
        // its status text has already moved on to "streaming…".
        if !snap.thought_streaming && !snap.message_streaming {
            match snap.system {
                Some(SystemMood::Stalled) => return Expression::Worried,
                Some(SystemMood::Starting) | Some(SystemMood::Switching) => {
                    return Expression::Alert;
                }
                _ => {}
            }
        }
        if matches!(
            snap.tool.as_ref().map(|t| t.state),
            Some(ToolSnapState::Running)
        ) {
            return Expression::Working;
        }
        if snap.thought_streaming {
            return Expression::Thinking;
        }
        if snap.message_streaming {
            return Expression::Speaking;
        }
        if snap.working {
            // Working with no visible stream or tool: waiting on the
            // model. Pondering covers it.
            return Expression::Thinking;
        }
        if matches!(snap.system, Some(SystemMood::Busy | SystemMood::Waiting)) {
            // System activity with no turn running (prep, model
            // churn between turns): awake and attentive, never asleep.
            return Expression::Thinking;
        }
        if !snap.working && tick - self.last_active >= SLEEP_AFTER_SECS && self.primed {
            return Expression::Sleeping;
        }
        Expression::Idle
    }

    fn lead_frame(&self, snap: &StageSnapshot, tick: f64) -> Frame {
        let expression = self.lead_expression(snap, tick);
        let phase = phase_for(&self.lead_name);
        let (prop, mut cue) = lead_prop_cue(expression, snap, tick, phase);
        let health = agent_health(&snap.lead_health);
        // Lead health rides at the very end of every cue (after any
        // plan segment) whenever signals exist, so the host can tint
        // just the suffix green/amber/red by band.
        if snap.lead_health.has_signal() {
            cue.push_str(&format!(" · {}", health.suffix()));
        }
        Frame {
            name: self.lead_name.clone(),
            role: Role::Lead,
            expression,
            face: face_for(expression, tick, phase),
            prop,
            cue,
            health,
        }
    }
}

/// Emoting sub-agents (just finished, just failed) take their bow
/// first, then running ones, then the merely present.
fn sub_priority(p: &Performer, tick: f64) -> u8 {
    if tick < p.celebrate_until || tick < p.worry_until {
        0
    } else if p.prev_state == ToolSnapState::Running && p.present {
        1
    } else if p.present {
        2
    } else {
        3
    }
}

fn sub_expression(p: &Performer, tick: f64) -> Expression {
    if tick < p.worry_until {
        return Expression::Worried;
    }
    if tick < p.celebrate_until {
        return Expression::Celebrating;
    }
    match p.prev_state {
        ToolSnapState::Running => Expression::Working,
        ToolSnapState::Pending => Expression::Thinking,
        ToolSnapState::Failed => Expression::Worried,
        ToolSnapState::Done => Expression::Idle,
    }
}

fn sub_frame(p: &Performer, tick: f64) -> Frame {
    let expression = sub_expression(p, tick);
    let phase = phase_for(&p.id);
    let (prop, cue) = match expression {
        Expression::Working => ("⇶".to_string(), "on it…".to_string()),
        Expression::Celebrating => ("★".to_string(), "done!".to_string()),
        Expression::Worried => ("?!".to_string(), "oh no…".to_string()),
        Expression::Thinking => ("…".to_string(), "queued…".to_string()),
        _ => (String::new(), "standing by".to_string()),
    };
    let health = agent_health(&p.health);
    let cue = if p.health.has_signal() {
        format!("{cue} · {}", health.suffix())
    } else {
        cue
    };
    Frame {
        name: p.name.clone(),
        role: Role::Subagent,
        expression,
        face: face_for(expression, tick, phase),
        prop,
        cue,
        health,
    }
}

/// The lead's prop (what it is holding) and cue (body-language words)
/// for this expression, including plan progress when relevant.
fn lead_prop_cue(
    expression: Expression,
    snap: &StageSnapshot,
    tick: f64,
    phase: f64,
) -> (String, String) {
    let plan_cue = snap.plan.and_then(|(done, total, _)| {
        if total > 0 {
            Some(format!("plan {done}/{total}"))
        } else {
            None
        }
    });
    // Health is appended by `lead_frame` after every cue shape, so
    // this helper only folds in the plan segment.
    let with_plan = |cue: &str| {
        let mut out = cue.to_string();
        if let Some(p) = &plan_cue {
            out.push_str(&format!(" · {p}"));
        }
        out
    };
    match expression {
        Expression::Working => {
            let kind = snap.tool.as_ref().map(|t| t.kind.as_str()).unwrap_or("");
            (tool_prop(kind).to_string(), with_plan(tool_cue(kind)))
        }
        Expression::Thinking => {
            let cue = match snap.system {
                Some(SystemMood::Busy) => "preparing…",
                Some(SystemMood::Waiting) => "waiting for first token…",
                _ => "pondering…",
            };
            (
                pick(&["…", "·", "…"], tick, 1.0, phase).to_string(),
                with_plan(cue),
            )
        }
        Expression::Speaking => (String::new(), with_plan("reporting…")),
        Expression::Celebrating => ("★".to_string(), "done!".to_string()),
        Expression::Worried => {
            if snap.system == Some(SystemMood::Stalled) {
                ("?!".to_string(), "stalled — see status…".to_string())
            } else {
                ("?!".to_string(), with_plan("oh no…"))
            }
        }
        Expression::Alert => {
            if snap.awaiting_permission {
                ("?".to_string(), "your call…".to_string())
            } else if snap.system == Some(SystemMood::Starting) {
                ("!".to_string(), "warming up…".to_string())
            } else if snap.system == Some(SystemMood::Switching) {
                ("!".to_string(), "switching models…".to_string())
            } else {
                ("!".to_string(), "heads up…".to_string())
            }
        }
        Expression::Proud => ("★".to_string(), "plan complete".to_string()),
        Expression::Sleeping => (
            pick(&["z", "Z", "z z"], tick, 0.5, phase).to_string(),
            "shhh…".to_string(),
        ),
        Expression::Idle => (String::new(), "ready".to_string()),
    }
}

/// Prop glyph per tool kind (mirrors the panel's tool icons).
fn tool_prop(kind: &str) -> &'static str {
    match kind {
        "read" => "⌕",
        "edit" => "✎",
        "delete" => "✗",
        "move" => "⇄",
        "search" => "⌕",
        "execute" => "▶",
        "think" => "∴",
        "fetch" => "⇣",
        _ => "•",
    }
}

fn tool_cue(kind: &str) -> &'static str {
    match kind {
        "read" => "reading…",
        "edit" => "editing…",
        "delete" => "deleting…",
        "move" => "moving…",
        "search" => "searching…",
        "execute" => "running…",
        "think" => "reasoning…",
        "fetch" => "fetching…",
        _ => "working…",
    }
}

/// Deterministic per-character phase so blinks/glances stay in sync
/// for the same character across frames but differ between cast
/// members.
fn phase_for(id: &str) -> f64 {
    let mut h: u32 = 0;
    for b in id.bytes() {
        h = h.wrapping_mul(31).wrapping_add(u32::from(b));
    }
    f64::from(h % 37) / 10.0
}

fn pick<'a>(opts: &[&'a str], tick: f64, hz: f64, phase: f64) -> &'a str {
    let idx = ((tick + phase) * hz) as usize % opts.len();
    opts[idx]
}

fn blinking(tick: f64, phase: f64) -> bool {
    (tick + phase) % 3.7 < 0.12
}

/// The animated face for an expression at this tick. Pure: same
/// (expression, tick, phase) always yields the same glyphs.
fn face_for(expression: Expression, tick: f64, phase: f64) -> String {
    let blink = blinking(tick, phase);
    match expression {
        Expression::Idle => {
            if blink {
                "(-‿-)".to_string()
            } else {
                "(•‿•)".to_string()
            }
        }
        Expression::Thinking => {
            if blink {
                "(-_-)".to_string()
            } else {
                pick(&["(◉_•)", "(•_•)", "(•_◉)"], tick, 0.8, phase).to_string()
            }
        }
        Expression::Speaking => {
            let mouth = pick(&["‿", "o", "‿", "ω"], tick, 5.0, phase);
            if blink {
                format!("(-{mouth}-)")
            } else {
                format!("(•{mouth}•)")
            }
        }
        Expression::Working => pick(&["(>_<)", "(•_•)", "(^_^)"], tick, 2.0, phase).to_string(),
        Expression::Celebrating => pick(&["(^▽^)", "(ᵔ▽ᵔ)"], tick, 3.0, phase).to_string(),
        Expression::Worried => pick(&["(×_×)", "(•﹏•)"], tick, 3.0, phase).to_string(),
        Expression::Alert => "(⊙_⊙)".to_string(),
        Expression::Sleeping => "(-_-)".to_string(),
        Expression::Proud => "(¬‿¬)".to_string(),
    }
}

/// Convenience for hosts that only have a status line: the lead's
/// cue words for a snapshot, ignoring animation state.
/// Classify the host's latest system status event into a
/// [`SystemMood`] from the agent lifecycle state and the live
/// status-line text (`Agent::status_text`). Pure and total: unknown
/// or healthy-streaming texts yield `None`, so the troupe falls back
/// to transcript-driven expressions. Rule order matters — the stall
/// watchdog text also mentions loading/downloading, and the waiting
/// text is a substring of it.
pub fn system_mood_for(starting: bool, status_text: &str) -> Option<SystemMood> {
    let t = status_text.to_ascii_lowercase();
    if t.contains("still waiting for first token") {
        Some(SystemMood::Stalled)
    } else if starting
        || t.contains("starting local")
        || t.contains("downloading")
        || t.contains("loading the model")
        || t.contains("loading model")
    {
        Some(SystemMood::Starting)
    } else if t.contains("switching model")
        || t.contains("trying model")
        || t.contains("discovering available models")
    {
        Some(SystemMood::Switching)
    } else if t.contains("waiting for first token") {
        Some(SystemMood::Waiting)
    } else if t.contains("scanning workspace")
        || t.contains("preparing request")
        || (t.contains("attaching") && t.contains("context"))
    {
        Some(SystemMood::Busy)
    } else {
        None
    }
}

pub fn lead_cue(snap: &StageSnapshot) -> String {
    let base = match snap.tool.as_ref().map(|t| t.state) {
        Some(ToolSnapState::Running) => {
            let kind = snap.tool.as_ref().map(|t| t.kind.as_str()).unwrap_or("");
            tool_cue(kind).to_string()
        }
        _ if snap.awaiting_permission => "your call…".to_string(),
        _ if snap.thought_streaming => "pondering…".to_string(),
        _ if snap.message_streaming => "reporting…".to_string(),
        _ if snap.system == Some(SystemMood::Stalled) => "stalled — see status…".to_string(),
        _ if snap.system == Some(SystemMood::Starting) => "warming up…".to_string(),
        _ if snap.system == Some(SystemMood::Switching) => "switching models…".to_string(),
        _ if snap.system == Some(SystemMood::Waiting) => "waiting for first token…".to_string(),
        _ if snap.system == Some(SystemMood::Busy) => "preparing…".to_string(),
        _ if snap.working => "pondering…".to_string(),
        _ => "ready".to_string(),
    };
    if snap.lead_health.has_signal() {
        format!("{base} · {}", agent_health(&snap.lead_health).suffix())
    } else {
        base
    }
}

/// Stable one-word label per expression, for telemetry readouts.
pub fn expression_label(e: Expression) -> &'static str {
    match e {
        Expression::Idle => "idle",
        Expression::Thinking => "thinking",
        Expression::Speaking => "speaking",
        Expression::Working => "working",
        Expression::Celebrating => "celebrating",
        Expression::Worried => "worried",
        Expression::Alert => "alert",
        Expression::Sleeping => "sleeping",
        Expression::Proud => "proud",
    }
}

/// Block meter for plan progress: `done` of `total` across `width`
/// cells (filled ▰, empty ▱), rounded to nearest. Empty when the
/// plan is unknown or the width is zero.
pub fn plan_meter(done: usize, total: usize, width: usize) -> String {
    if width == 0 || total == 0 {
        return String::new();
    }
    let filled = ((done.min(total) * width + total / 2) / total).min(width);
    let mut s = "▰".repeat(filled);
    s.push_str(&"▱".repeat(width - filled));
    s
}

/// Marquee ticker over recent system status events: the events
/// joined by ✦ and scrolled left at 8 chars/sec with wrap, so a
/// history of Waiting/Stalled/Switching stays legible beside the
/// faces reacting to it. `None` when the history is empty.
pub fn ticker_line(history: &[String], tick: f64, width: usize) -> Option<String> {
    if history.is_empty() {
        return None;
    }
    if width == 0 {
        return Some(String::new());
    }
    let mut cycle: Vec<char> = history.join("  ✦  ").chars().collect();
    cycle.extend("  ✦  ".chars());
    let n = cycle.len();
    let off = ((tick.max(0.0) * 8.0) as usize) % n;
    Some((0..width).map(|i| cycle[(off + i) % n]).collect())
}

/// Index helpers for hosts rendering a compact cast list: names of
/// sub-agents currently on stage, sorted for display.
pub fn sub_names(snap: &StageSnapshot) -> Vec<String> {
    let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
    for sub in &snap.subagents {
        seen.entry(sub.id.as_str()).or_insert(sub.name.as_str());
    }
    seen.values().map(|s| s.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(id: &str, kind: &str, state: ToolSnapState) -> ToolSnap {
        ToolSnap {
            id: id.into(),
            kind: kind.into(),
            state,
        }
    }

    fn working_with_tool(state: ToolSnapState) -> StageSnapshot {
        StageSnapshot {
            working: true,
            tool: Some(tool("t1", "edit", state)),
            ..StageSnapshot::default()
        }
    }

    #[test]
    fn lead_expression_follows_the_performance() {
        let mut troupe = Troupe::new("termed");
        // Thinking while reasoning streams.
        let snap = StageSnapshot {
            working: true,
            thought_streaming: true,
            ..StageSnapshot::default()
        };
        let stage = troupe.sync(&snap, 1.0);
        assert_eq!(stage.frames[0].expression, Expression::Thinking);
        assert_eq!(stage.frames[0].name, "termed");
        assert_eq!(stage.frames[0].role, Role::Lead);

        // Speaking while the reply streams.
        let snap = StageSnapshot {
            working: true,
            message_streaming: true,
            ..StageSnapshot::default()
        };
        let stage = troupe.sync(&snap, 1.2);
        assert_eq!(stage.frames[0].expression, Expression::Speaking);

        // Working while a tool runs, prop in hand.
        let stage = troupe.sync(&working_with_tool(ToolSnapState::Running), 1.4);
        assert_eq!(stage.frames[0].expression, Expression::Working);
        assert_eq!(stage.frames[0].prop, "✎");
        assert!(stage.frames[0].cue.contains("editing"));

        // Done: celebration flash, then back to rest.
        let stage = troupe.sync(&working_with_tool(ToolSnapState::Done), 2.0);
        assert_eq!(stage.frames[0].expression, Expression::Celebrating);
        let stage = troupe.sync(
            &working_with_tool(ToolSnapState::Done),
            2.0 + CELEBRATE_SECS + 0.5,
        );
        assert_eq!(stage.frames[0].expression, Expression::Thinking);
    }

    #[test]
    fn tool_failure_and_error_notice_worry_the_lead() {
        let mut troupe = Troupe::new("agent");
        troupe.sync(&working_with_tool(ToolSnapState::Running), 1.0);
        let stage = troupe.sync(&working_with_tool(ToolSnapState::Failed), 1.5);
        assert_eq!(stage.frames[0].expression, Expression::Worried);

        let mut snap = working_with_tool(ToolSnapState::Failed);
        snap.notice = Some((7, true));
        let stage = troupe.sync(&snap, 5.0);
        assert_eq!(stage.frames[0].expression, Expression::Worried);
        // The same notice does not re-trigger later.
        let stage = troupe.sync(&snap, 5.0 + WORRY_SECS + 0.5);
        assert_ne!(stage.frames[0].expression, Expression::Worried);

        // An info notice raises a brief alert instead.
        let mut snap = working_with_tool(ToolSnapState::Done);
        snap.notice = Some((8, false));
        let stage = troupe.sync(&snap, 20.0);
        assert_eq!(stage.frames[0].expression, Expression::Alert);
        assert_eq!(stage.frames[0].prop, "!");
    }

    #[test]
    fn permission_and_plan_completion_take_the_stage() {
        let mut troupe = Troupe::new("agent");
        let mut snap = working_with_tool(ToolSnapState::Running);
        snap.awaiting_permission = true;
        let stage = troupe.sync(&snap, 1.0);
        assert_eq!(stage.frames[0].expression, Expression::Alert);
        assert_eq!(stage.frames[0].prop, "?");
        assert_eq!(stage.frames[0].cue, "your call…");

        // Plan ticks up in the cue, then completion turns proud.
        let mut snap = StageSnapshot {
            working: true,
            plan: Some((1, 3, Some(1))),
            ..StageSnapshot::default()
        };
        let stage = troupe.sync(&snap, 2.0);
        assert!(
            stage.frames[0].cue.contains("plan 1/3"),
            "{}",
            stage.frames[0].cue
        );
        snap.plan = Some((3, 3, None));
        snap.working = false;
        let stage = troupe.sync(&snap, 3.0);
        assert_eq!(stage.frames[0].expression, Expression::Proud);
        assert!(stage.frames[0].cue.contains("plan complete"));
    }

    #[test]
    fn sub_agents_join_leave_and_collapse() {
        let mut troupe = Troupe::new("agent");
        let mut snap = StageSnapshot {
            working: true,
            ..StageSnapshot::default()
        };
        for i in 0..5 {
            snap.subagents.push(SubSnap {
                id: format!("s{i}"),
                name: format!("helper-{i}"),
                state: ToolSnapState::Running,
                ..Default::default()
            });
        }
        let stage = troupe.sync(&snap, 1.0);
        assert_eq!(stage.frames.len(), 1 + MAX_VISIBLE_SUBS);
        assert_eq!(stage.extra_subs, 2);
        assert!(
            stage.frames[1..]
                .iter()
                .all(|f| f.expression == Expression::Working && f.role == Role::Subagent)
        );

        // One finishes: still on stage, celebrating.
        snap.subagents[0].state = ToolSnapState::Done;
        let stage = troupe.sync(&snap, 2.0);
        let finished = stage
            .frames
            .iter()
            .find(|f| f.name == "helper-0")
            .expect("finished sub stays for its bow");
        assert_eq!(finished.expression, Expression::Celebrating);

        // All leave the snapshot and emotions fade: stage empties.
        snap.subagents.clear();
        let stage = troupe.sync(&snap, 2.0 + CELEBRATE_SECS + 1.0);
        assert_eq!(stage.frames.len(), 1);
        assert_eq!(stage.extra_subs, 0);
    }

    #[test]
    fn faces_are_deterministic_and_blink() {
        let a = face_for(Expression::Idle, 1.234, 0.5);
        let b = face_for(Expression::Idle, 1.234, 0.5);
        assert_eq!(a, b);
        // Somewhere in a few seconds the idle face blinks shut.
        let mut saw_blink = false;
        let mut tick = 0.0;
        while tick < 8.0 {
            if face_for(Expression::Idle, tick, 0.5) == "(-‿-)" {
                saw_blink = true;
                break;
            }
            tick += 0.05;
        }
        assert!(saw_blink);
        // Alert never blinks.
        assert_eq!(face_for(Expression::Alert, 0.05, 0.5), "(⊙_⊙)");
    }

    #[test]
    fn idle_lead_falls_asleep_and_quiet_stage_resets() {
        let mut troupe = Troupe::new("agent");
        let snap = StageSnapshot {
            working: true,
            thought_streaming: true,
            ..StageSnapshot::default()
        };
        troupe.sync(&snap, 1.0);
        let quiet = StageSnapshot::default();
        let stage = troupe.sync(&quiet, 1.0 + SLEEP_AFTER_SECS + 1.0);
        assert_eq!(stage.frames[0].expression, Expression::Sleeping);
        assert!(
            ["z", "Z", "z z"].contains(&stage.frames[0].prop.as_str()),
            "{}",
            stage.frames[0].prop
        );

        // A fresh quiet stage (new chat) forgets old notices, so a
        // reused sequence number does not re-trigger worry.
        troupe.sync(
            &StageSnapshot {
                notice: Some((3, true)),
                ..StageSnapshot::default()
            },
            40.0,
        );
        troupe.sync(&quiet, 41.0);
        let stage = troupe.sync(
            &StageSnapshot {
                notice: Some((3, true)),
                ..StageSnapshot::default()
            },
            42.0,
        );
        assert_eq!(stage.frames[0].expression, Expression::Worried);
    }

    #[test]
    fn lead_cue_summarises_without_state() {
        let mut snap = working_with_tool(ToolSnapState::Running);
        assert_eq!(lead_cue(&snap), "editing…");
        snap.tool = None;
        snap.message_streaming = true;
        assert_eq!(lead_cue(&snap), "reporting…");
        assert_eq!(lead_cue(&StageSnapshot::default()), "ready");
    }

    #[test]
    fn system_mood_classifies_status_events() {
        // The watchdog escalation wins over the loading/downloading
        // words its own text carries, and over the plainer waiting
        // text it contains.
        assert_eq!(
            system_mood_for(
                false,
                "Still waiting for first token from Local ONNX (m) — 30s. \
                 The server may still be loading/downloading the model…"
            ),
            Some(SystemMood::Stalled)
        );
        assert_eq!(system_mood_for(true, ""), Some(SystemMood::Starting));
        assert_eq!(
            system_mood_for(false, "Starting local ONNX server on this machine…"),
            Some(SystemMood::Starting)
        );
        assert_eq!(
            system_mood_for(false, "Downloading model files…"),
            Some(SystemMood::Starting)
        );
        assert_eq!(
            system_mood_for(false, "Switching model to qwen…"),
            Some(SystemMood::Switching)
        );
        assert_eq!(
            system_mood_for(false, "Trying model llama…"),
            Some(SystemMood::Switching)
        );
        assert_eq!(
            system_mood_for(false, "Discovering available models from provider…"),
            Some(SystemMood::Switching)
        );
        assert_eq!(
            system_mood_for(false, "Querying Local ONNX (m) — waiting for first token…"),
            Some(SystemMood::Waiting)
        );
        assert_eq!(
            system_mood_for(false, "Scanning workspace files…"),
            Some(SystemMood::Busy)
        );
        assert_eq!(
            system_mood_for(false, "Preparing request & attaching workspace context…"),
            Some(SystemMood::Busy)
        );
        // Healthy streaming / unrelated texts stay transcript-driven.
        assert_eq!(
            system_mood_for(false, "Streaming reply from termed (120 chars)…"),
            None
        );
        assert_eq!(system_mood_for(false, "Running tool edit…"), None);
        assert_eq!(system_mood_for(false, ""), None);
    }

    #[test]
    fn lead_tracks_system_status_events() {
        let mut troupe = Troupe::new("termed");
        let base = |system: SystemMood| StageSnapshot {
            working: true,
            system: Some(system),
            ..StageSnapshot::default()
        };
        // Stalled: held worry with the status cue, for as long as the
        // watchdog text stands.
        let stage = troupe.sync(&base(SystemMood::Stalled), 1.0);
        assert_eq!(stage.frames[0].expression, Expression::Worried);
        assert!(
            stage.frames[0].cue.contains("stalled"),
            "{}",
            stage.frames[0].cue
        );
        // Starting / switching: held alert with aligned cues.
        let stage = troupe.sync(&base(SystemMood::Starting), 2.0);
        assert_eq!(stage.frames[0].expression, Expression::Alert);
        assert!(
            stage.frames[0].cue.contains("warming up"),
            "{}",
            stage.frames[0].cue
        );
        let stage = troupe.sync(&base(SystemMood::Switching), 3.0);
        assert_eq!(stage.frames[0].expression, Expression::Alert);
        assert!(
            stage.frames[0].cue.contains("switching"),
            "{}",
            stage.frames[0].cue
        );
        // Waiting / busy: thinking, with the status-aligned cue.
        let stage = troupe.sync(&base(SystemMood::Waiting), 4.0);
        assert_eq!(stage.frames[0].expression, Expression::Thinking);
        assert!(
            stage.frames[0].cue.contains("waiting for first token"),
            "{}",
            stage.frames[0].cue
        );
        let stage = troupe.sync(&base(SystemMood::Busy), 5.0);
        assert_eq!(stage.frames[0].expression, Expression::Thinking);
        assert!(
            stage.frames[0].cue.contains("preparing"),
            "{}",
            stage.frames[0].cue
        );
        // Visible streaming always outranks system mood.
        let mut snap = base(SystemMood::Stalled);
        snap.message_streaming = true;
        let stage = troupe.sync(&snap, 6.0);
        assert_eq!(stage.frames[0].expression, Expression::Speaking);
        // The stateless cue helper agrees.
        assert_eq!(
            lead_cue(&base(SystemMood::Stalled)),
            "stalled — see status…"
        );
        assert_eq!(
            lead_cue(&base(SystemMood::Waiting)),
            "waiting for first token…"
        );
        // System activity alone (no turn running) never falls asleep.
        let idle_waiting = StageSnapshot {
            system: Some(SystemMood::Waiting),
            ..StageSnapshot::default()
        };
        let stage = troupe.sync(&idle_waiting, 6.0 + SLEEP_AFTER_SECS + 60.0);
        assert_eq!(stage.frames[0].expression, Expression::Thinking);
    }

    #[test]
    fn telemetry_helpers_label_meter_and_ticker() {
        // Every expression has a distinct stable label.
        let all = [
            Expression::Idle,
            Expression::Thinking,
            Expression::Speaking,
            Expression::Working,
            Expression::Celebrating,
            Expression::Worried,
            Expression::Alert,
            Expression::Sleeping,
            Expression::Proud,
        ];
        let labels: Vec<&str> = all.iter().map(|e| expression_label(*e)).collect();
        assert_eq!(labels.len(), 9);
        let mut sorted = labels.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 9, "labels must be distinct: {labels:?}");
        assert_eq!(expression_label(Expression::Worried), "worried");

        // Plan meter rounds to nearest cell and clamps overstrike.
        assert_eq!(plan_meter(0, 5, 5), "▱▱▱▱▱");
        assert_eq!(plan_meter(2, 5, 5), "▰▰▱▱▱");
        assert_eq!(plan_meter(1, 3, 5), "▰▰▱▱▱");
        assert_eq!(plan_meter(5, 5, 5), "▰▰▰▰▰");
        assert_eq!(plan_meter(9, 5, 5), "▰▰▰▰▰");
        assert_eq!(plan_meter(1, 0, 5), "");
        assert_eq!(plan_meter(1, 3, 0), "");

        // Ticker: absent without history, exact width, deterministic,
        // and scrolling with the tick.
        assert!(ticker_line(&[], 0.0, 20).is_none());
        let history = vec![
            "Querying Local ONNX — waiting for first token…".to_string(),
            "Still waiting for first token from Local ONNX — 30s".to_string(),
        ];
        let a = ticker_line(&history, 0.0, 24).unwrap();
        assert_eq!(a.chars().count(), 24);
        assert!(a.starts_with("Querying"), "{a}");
        assert_eq!(a, ticker_line(&history, 0.0, 24).unwrap());
        let b = ticker_line(&history, 2.0, 24).unwrap();
        assert_ne!(a, b, "ticker must scroll");
        assert_eq!(ticker_line(&history, 1.0, 0), Some(String::new()));
    }

    #[test]
    fn health_blends_outcomes_and_deadline_pressure() {
        let h = |successes, failures, frac| {
            agent_health(&HealthInputs {
                successes,
                failures,
                deadline_frac: frac,
            })
        };
        // No signals → neutral healthy.
        assert_eq!(
            h(0, 0, None),
            Health {
                score: 100,
                band: HealthBand::Healthy
            }
        );
        // All-success and all-failure command sets.
        assert_eq!(h(10, 0, None).score, 100);
        assert_eq!(
            h(0, 10, None),
            Health {
                score: 35,
                band: HealthBand::Failing
            }
        );
        // Partial working: half the command sets landed → outcome 50,
        // blended with neutral time (100): 0.65*50 + 0.35*100 = 67.5 → 68.
        let partial = h(5, 5, None);
        assert_eq!(partial.score, 68);
        assert_eq!(partial.band, HealthBand::Degraded);
        // Deadline pressure drains even a perfect record.
        assert_eq!(h(10, 0, Some(0.5)).score, 83); // 65 + 17.5 → 83 (0.65*100+0.35*50=82.5→83)
        assert_eq!(h(10, 0, Some(0.25)).band, HealthBand::Healthy); // 65+8.75=73.75→74
        // Expired deadline caps into the failing band.
        let expired = h(10, 0, Some(0.0));
        assert_eq!(expired.band, HealthBand::Failing);
        assert!(expired.score <= 39);
        // Hearts meter + labels follow the score.
        assert_eq!(
            Health {
                score: 100,
                band: HealthBand::Healthy
            }
            .glyphs(),
            "♥♥♥"
        );
        assert_eq!(
            Health {
                score: 50,
                band: HealthBand::Degraded
            }
            .glyphs(),
            "♥♥♡"
        );
        assert_eq!(
            Health {
                score: 0,
                band: HealthBand::Failing
            }
            .glyphs(),
            "♡♡♡"
        );
        assert_eq!(
            Health {
                score: 50,
                band: HealthBand::Degraded
            }
            .label(),
            "degraded"
        );
        assert_eq!(
            Health {
                score: 82,
                band: HealthBand::Healthy
            }
            .suffix(),
            "♥♥♡ 82%"
        );
        // Signal detection: bare defaults stay silent.
        assert!(!HealthInputs::default().has_signal());
        assert!(
            HealthInputs {
                successes: 1,
                failures: 0,
                deadline_frac: None
            }
            .has_signal()
        );
        assert!(
            HealthInputs {
                successes: 0,
                failures: 0,
                deadline_frac: Some(0.9)
            }
            .has_signal()
        );
    }

    #[test]
    fn failing_health_worries_the_lead_and_shows_in_cues() {
        let mut troupe = Troupe::new("termed");
        // Mostly-failed command sets (1/10 landed): degraded health
        // (0.65*10 + 0.35*100 = 41.5 → 42) shown in the cue.
        let snap = StageSnapshot {
            working: true,
            lead_health: HealthInputs {
                successes: 1,
                failures: 9,
                deadline_frac: None,
            },
            ..StageSnapshot::default()
        };
        let stage = troupe.sync(&snap, 1.0);
        assert_eq!(stage.frames[0].health.band, HealthBand::Degraded);
        assert_eq!(stage.frames[0].health.score, 42);
        assert!(
            stage.frames[0].cue.contains("42%"),
            "{}",
            stage.frames[0].cue
        );
        // Collapsed outcomes (0/10): failing health holds a worried face.
        let snap = StageSnapshot {
            working: true,
            lead_health: HealthInputs {
                successes: 0,
                failures: 10,
                deadline_frac: None,
            },
            ..StageSnapshot::default()
        };
        let stage = troupe.sync(&snap, 2.0);
        assert_eq!(stage.frames[0].expression, Expression::Worried);
        assert_eq!(stage.frames[0].health.score, 35);
        // Stateless cue helper agrees, and stays bare without signals.
        assert!(lead_cue(&snap).contains("♥"), "{}", lead_cue(&snap));
        let bare = StageSnapshot {
            working: true,
            ..StageSnapshot::default()
        };
        assert_eq!(lead_cue(&bare), "pondering…");
        assert_eq!(troupe.sync(&bare, 3.0).frames[0].health.score, 100);
    }
}
