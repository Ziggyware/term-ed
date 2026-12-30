# Avant-Garde Improvements (AV-01 … AV-20)

> Continued by [docs/avant-garde-2027.md](avant-garde-2027.md) (AV-21…40)
> [docs/avant-garde-everyday.md](avant-garde-everyday.md) (AV-41…60), and
> [docs/avant-garde-symbiotic.md](avant-garde-symbiotic.md) (AV-61…80).

Twenty improvements that sit **deliberately outside** the safety/planning
programme currently being implemented — DAG planning, checkpoints,
verification gates, review/test feedback, adaptive context compaction,
query planning, provenance, redaction, trust boundaries, scoped
permissions, audited/idempotent tools, dry-run patches, run
cancellation, model routing, adaptive sampling, persistent
conversations, and evaluation.

Each feature below is implemented as a pure, deterministic core in
[`src/avant/`](../src/avant/) with unit tests, exposed through the
public integration tests in [`tests/avant_garde.rs`](../tests/avant_garde.rs),
and gated by the persisted `avant` settings section
(master switch + per-feature `AV-NN` disables; see
[`docs/agent-configuration.md`](agent-configuration.md)). The registry
in `src/avant/mod.rs` (`FEATURES`, `by_id`, `enabled_features`,
`report`) is the single source of truth for ids and summaries.

## Why these twenty are *different* from the in-flight list

| AV | Feature | Nearest in-flight neighbour — and the distinction |
|---|---|---|
| AV-01 | Counterfactual Futures Tournament | *DAG planning* executes one plan; this competes several mutually exclusive futures before any executes. |
| AV-02 | Causal Time-Travel Graph | *Checkpoints* are linear restore points; this is a branching history graph navigated by LCA/merge-base. |
| AV-03 | Intent Lattice Clarifier | *Query planning* retrieves context; this plans *dialogue* — the maximally informative question. |
| AV-04 | Failure Museum | *Evaluation* grades outputs; this is cross-run episodic immune memory consulted *before* acting. |
| AV-05 | Opportunistic Dreaming | *Compaction* shrinks a context; *persistence* stores transcripts. Dreaming distils episodes into procedures. |
| AV-06 | What-If Trade-off Sliders | *Model routing* picks a model; sliders pick agent *conduct* (branches, brevity, interruption eagerness). |
| AV-07 | Interruption Thermostat | *Run cancellation* stops runs; the thermostat batches the *notices* runs produce. |
| AV-08 | Flow-State Guard | *Adaptive sampling* varies generation; this reads typing rhythm and protects deep flow. |
| AV-09 | Apprenticeship Decay | *Persistent conversations* remember chats; this models the *user's skill* per concept. |
| AV-10 | Serendipity Engine | *Query planning* serves intent; this budgets deliberate, exposure-penalised deviation from intent. |
| AV-11 | Workspace Prognostics | *Query planning* answers; the twin forecasts the next questions and pre-warms for them. |
| AV-12 | Tech-Debt Interest Accrual | *Evaluation* scores correctness; debt compounds over *time* like interest. |
| AV-13 | Semantic Skeleton Reader | *Context compaction* shrinks model input; the skeleton folds code for *human* reading in the editor. |
| AV-14 | Documentation Drift Sentinel | *Verification gates* block runs; the sentinel is a non-blocking radar over documentation truth. |
| AV-15 | Cross-Project Pollination | *Persistent conversations* keep one repo's history; pollination moves distilled patterns *between* repos. |
| AV-16 | Energy-Aware Choreography | *Model routing* picks models; choreography picks *moments* from battery/thermal state. |
| AV-17 | Sonification of Structure | *Review/test feedback* is textual; sonification is a non-visual audio grammar for structure. |
| AV-18 | Polyphonic Lane Assignment | *Scoped permissions* authorise; lanes *coordinate* simultaneous writers like musical parts. |
| AV-19 | Presence Ghosts | *Trust boundaries* police machines; ghosts are ephemeral human presence (who/where/what). |
| AV-20 | Dwell-to-Invoke Intent | *Persistent conversations* start from typed prompts; dwell infers intent from cursor-rest timing. |

## Suite I — Speculation & Time

### AV-01 Counterfactual Futures Tournament (`src/avant/speculation.rs`)
Spawn K mutually exclusive candidate futures for one task, each scored
on predicted risk/cost/coverage. A future is eliminated only when
dominated on every axis (Pareto); the champion is the best-scoring
survivor. Host integration: the builtin agent loop calls
`tournament()` before executing a plan; AV-06's novelty slider sets K
(falling back to `avant.speculation_branches`).

### AV-02 Causal Time-Travel Graph (`src/avant/time_travel.rs`)
Every edit is a node; undo moves a present-pointer instead of popping
a stack, so editing from an old state grows a branch. Provides causal
replay order, branch tips, ancestors, and lowest-common-ancestor as a
merge base for reuniting branches. Host integration: editor history
(`src/document.rs`/`src/editor.rs`) can adopt the graph beside the
existing undo stacks.

### AV-03 Intent Lattice Clarifier (`src/avant/intent.rs`)
Ambiguous prompts become a probability lattice over interpretations.
Shannon entropy decides whether to ask at all; the chosen question is
the partition with maximum expected information gain. Host
integration: agent prompt intake (`src/agent.rs::prompt`).

### AV-04 Failure Museum (`src/avant/immune.rs`)
Failures are normalised into signatures (tool + kind + masked message
tokens, digits→`#`) and merged by repetition. Before a plan runs,
steps are matched by token-Jaccard against the museum; risk decays
with a 30-day half-life and grows with repetition, so the workspace
recognises pathogens it has survived. Host integration: supervision
ledger failures feed `Museum::record`; planners call `Museum::warn`.

### AV-05 Opportunistic Dreaming (`src/avant/dreaming.rs`)
During idle windows, recent episodes are replayed and recurring
contiguous step sequences (length 2–3, support ≥ threshold) are mined
into candidate skills; episodes older than a season are reported as
decayed for pruning. Host integration: idle scheduler in
`src/automation.rs`, gated by `avant.dream_idle_secs` and AV-16's
energy budget.

## Suite II — Cognition & Attention

### AV-06 What-If Trade-off Sliders (`src/avant/sliders.rs`)
A five-axis preference vector (speed, correctness, brevity, autonomy,
novelty) with named presets (Cautious/Balanced/Bold) that blend
linearly. `conduct()` maps the vector to tournament size, report
length, interrupt threshold and explanation depth — posture in terms
users can steer mid-task.

### AV-07 Interruption Thermostat (`src/avant/attention.rs`)
Notices carry urgency; activity (deep typing / reading / idle / away)
carries a tolerance. Below tolerance, notices queue and later release
as a coalesced per-kind digest instead of a ping stream. Host
integration: agent-panel notifications and supervision events.

### AV-08 Flow-State Guard (`src/avant/attention.rs`)
Inter-keystroke intervals classify the user as deep-flow (fast +
steady, low coefficient of variation), steady, hesitant, or away.
Deep flow admits only Urgent notices — the sensor that drives AV-07.

### AV-09 Apprenticeship Scaffolding Decay (`src/avant/learning.rs`)
Per-concept mastery in [0,1]: success closes a quarter of the gap,
failure cuts it back, disuse decays it (30-day half-life).
Explanation depth walks Walkthrough → Guided → Hint → Silent as
mastery grows, adjustable by one notch from the AV-06 posture. Host
integration: agent "why" annotations on edits.

### AV-10 Serendipity Engine (`src/avant/serendipity.rs`)
A small explicit budget for useful tangents (forgotten TODOs, dormant
utilities), scored usefulness × novelty ÷ (1 + times shown), so the
same tangent never nags twice. Arrives via AV-07 at Ambient urgency,
never mid-flow.

## Suite III — Living Workspace

### AV-11 Workspace Prognostics (`src/avant/prognostics.rs`)
A digital twin from edit history: recency-weighted churn (7-day
half-life) finds hot files, co-change pairs propagate pressure between
partners, and failing-test adjacency raises breakage risk. Output is
a forecast watchlist with human-readable reasons — pre-warm indexes,
warn before touching coupled hot files.

### AV-12 Tech-Debt Interest Accrual (`src/avant/debt.rs`)
Debt items compound daily (`balance − repayments`, floored at zero).
The portfolio report ranks by accrued interest — "the most expensive
thing we keep not fixing" — and `days_to_double` gives each item's
half-life of doom. Surface as a quiet editor debt clock.

### AV-13 Semantic Skeleton Reader (`src/avant/skeleton.rs`)
Importance-ordered folding for humans: entry points always survive a
line budget, then the focused symbol, then the densest remaining
symbols; output preserves file order. Phone screens get the 40 lines
that matter from a 4,000-line file. Host integration: editor view
folding alongside `src/ui/editor_view.rs`.

### AV-14 Living Documentation Drift Sentinel (`src/avant/drift.rs`)
Structured doc claims (symbol + stated signature + verified day) are
continuously compared with the live symbol table: Missing,
SignatureChanged, or Stale (>90 days unverified). A radar, never a
gate. Host integration: outline/diagnostics refresh path.

### AV-15 Cross-Project Pollination (`src/avant/pollination.rs`)
Proven patterns become cards (name, shape tokens, tags); gaps in
another project whose shape resembles the card's home ground receive
transplant proposals ranked by fit (0.7·shape + 0.3·tags Jaccard).

## Suite IV — Body, People & Senses

### AV-16 Energy-Aware Choreography (`src/avant/energy.rs`)
Each job carries an estimated energy cost and deferrability. Against
battery %, plugged state and thermal state (Cool/Warm/Hot budget
factors), urgent and non-deferrable work always runs while deferrable
work waits for a charger or a cooler moment. This is the budget
AV-05 dreaming (and index rebuilds) spend from.

### AV-17 Sonification of Structure (`src/avant/sonify.rs`)
Nesting depth climbs a pentatonic ladder (60, 62, 64, 67, 69, 72…),
brackets get rising/falling motifs, diagnostics get a
timbre×duration severity ladder. Pure cue grammar — hosts render via
AG-UI audio or speech. Eyes-free, phone-in-pocket navigation.

### AV-18 Polyphonic Lane Assignment (`src/avant/polyphony.rs`)
Concurrent writers take lanes — Melody (human), Harmony (assistants),
Bass (refactors), Percussion (sweeps). Overlapping scopes between
voices are collisions; `assignable` lets priority win (the melody is
never blocked). Complements presence (AV-19): lanes decide who may
write, ghosts decide who is near.

### AV-19 Presence Ghosts (`src/avant/presence.rs`)
Ephemeral who/where/what records with heartbeat TTLs: upsert on
heartbeat, fade from the roster as heartbeats age, expire in bulk.
Render as margin marks beside collaborators' cursors.

### AV-20 Dwell-to-Invoke Ambient Intent (`src/avant/dwell.rs`)
Cursor-rest timing infers micro-intents without opening a prompt:
long still dwell → Explain, lingered large selection → Refactor,
restless oscillation → SearchUses, moderate dwell → Test. `menu()`
ranks the inference first. Built for touch-first phones.

## How the twenty compose

- **Sliders → Tournament/Thermostat/Apprenticeship:** novelty sets AV-01
  entrants; autonomy sets AV-07's threshold; correctness+brevity nudge
  AV-09 depth.
- **Flow → Thermostat → Serendipity:** AV-08 senses rhythm, AV-07
  batches by it, AV-10 spends its tangent budget only into calm.
- **Museum → Tournament:** AV-04 warnings can feed AV-01 risk scores,
  so futures repeating past disasters enter already penalised.
- **Energy → Dreaming:** AV-16's budget is the purse AV-05 spends
  during idle windows (`avant.dream_idle_secs` says when idle starts).
- **Prognostics → Skeleton:** AV-11's hot file becomes AV-13's focus
  symbol when the user opens it.

## Configuration

```jsonc
"avant": {
  "enabled": true,               // master switch
  "disabled": ["AV-17"],         // per-feature ids, AV-01..AV-80
  "speculation_branches": 3,     // AV-01 default entrants (1..=8)
  "dream_idle_secs": 120,        // AV-05 idle threshold (<= 86400)
  "energy_guard": true           // AV-16 respect battery/thermal limits
}
```

Old settings files without an `avant` section load with these
defaults (serde container default, same pattern as `autofix`).
Unknown ids in `disabled` are rejected by `Preferences::validate`.

## Status

Implemented in this change: the twenty pure cores
(`src/avant/*.rs`, each with unit tests), the registry + JSON
`report()`, the persisted `avant` config section with validation and
management-allowlist reasons, and public-API integration tests
(`tests/avant_garde.rs`). Host wiring (agent loop, supervision
ledger, editor views, settings UI rows) calls these cores from the
integration points listed per feature; the cores intentionally have
no I/O so they are safe to call from any host surface.
