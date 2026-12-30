# Avant-Garde Faces — AV-81 Agent Face Theatre

Expressive animated characters for the agent and its sub-agents,
continuing [`docs/avant-garde-symbiotic.md`](avant-garde-symbiotic.md)
(AV-61…80). The core lives in
[`src/avant/faces.rs`](../src/avant/faces.rs); the agent panel
renders it at the top of the transcript.

## The cast

- **The lead agent** gets a face for every beat of a turn:
  pondering (`◉_•`) while it reasons, talking (`•o•`, mouth moving)
  while its reply streams, straining (`>_<`) with a prop in hand
  while a tool runs (`⌕` reading, `✎` editing, `▶` executing…),
  celebrating (`^▽^ ★`) for a moment when work lands, worried
  (`×_×`) when a tool fails or an error notice arrives, wide-eyed
  (`⊙_⊙ ?`) while a permission card waits for you, proudly smug
  (`¬‿¬`) when the last plan step completes, and eventually asleep
  (`-_-) z`) if the stage sits quiet.
- **Sub-agents** (delegated `delegate_task` workers) join as their
  own performers: working (`⇶ on it…`) while they run, taking a
  little bow (`done!`) when they return, `oh no…` when they fail.
  Up to three are visible at once; the rest collapse into
  “+N more in the wings”.

Cues under each face narrate the moment in words — `editing… ·
plan 2/5` — so the stage reads as both theatre and status line.

## How it works

The panel derives a plain-data `StageSnapshot` from the transcript
tail on every frame (streaming flags, latest tool, plan progress,
pending permission, latest notice, delegate cards) and hands it to
the troupe with the current tick in seconds. Animation (blinks,
glances, mouth flaps, strain cycles) is a pure function of that
tick, with a per-character phase so the cast blinks out of sync.
The troupe itself only remembers *transitions* between snapshots —
tool finished, notice arrived, plan completed — to flash
celebrations, worries, and pride for a few seconds before the face
settles back to whatever the work is doing now.

This is not a replacement for the neon creatures
(`src/neon.rs`): those are single-glyph mood indicators for static
chrome (title bar, caret, terminal prompt, status bar) driven by
focus/activity. Faces react to *semantics* — the difference
between thinking, speaking, succeeding, failing, and asking
permission — and each sub-agent is a character, not a counter.

## Health

Every cast member carries a health score (0–100) blended from two
measured signals (`agent_health` in `src/avant/faces.rs`):
command-set outcomes (65%) — the success ratio over counted tool
operations, so partial working with mixed results lands mid-scale
— and deadline pressure (35%) — the fraction of the nearest
overwatch task budget remaining, draining as time runs out. An
expired deadline caps the score into the failing band.

Bands render green (healthy ≥70), amber (degraded ≥40) and red
(failing <40): the heart meter and percentage (`♥♥♡ 68%`)
appended to each cue whenever signals exist is tinted by band —
including under the AV-83 luxe plasma layer, on the phone-width
mini stage too (percent-only there). Failing lead health holds
a worried face until outcomes or deadlines recover. The lead's
outcomes count finished tool cards in the transcript; sub-agents
count their overwatch task outcomes (falling back to their own
card), with per-worker deadline fractions from live records.

## Controls

Shipped enabled like the rest of the suite; turn it off by adding
`"AV-81"` to `avant.disabled` in AI settings — the usual
per-feature gate, no new schema. On narrow
panels (12–24 columns) a phone-width mini stage keeps the lead's
face on one row; below 12 columns the stage hides. The troupe
syncs at every width, so transitions stay correct across resizes.
Under the stage, an overwatch strip counts live supervision
tasks (running / queued / waiting / troubled) from
`automation.overwatch` records — the busiest few live tasks are
listed under the counts with elapsed/budget seconds, troubled
tasks first. A telemetry line under the cast shows wall clock,
cast size, the lead's expression label and a plan meter
(`plan_meter`); a marquee ticker (`ticker_line`) replays the
recent system status events the lead is reacting to.

Below the transcript, the whole-system view is a 3D world you
can fly around — drawn as sprite art, not wireframe. A
perspective camera orbits a workshop space (shelf planks and
backboard panels only — no floor-grid noise); every subsystem
is a big shaded block-character sprite standing in it, painter-
sorted by depth with a contact shadow, and a floating nameplate
says what it is: overwatch tasks are rigged jars on the shelves
(liquid level by state, deadline sand at the base, status glyph
in the glass), the plan is a pinned blueprint, tool hooks line
a back-wall rail tinted by each kind's outcome history, the
context window is a glass tank whose fill drains
green→amber→red, plugin machines run down the left wall under
their names, editor sheets stand along the right wall, a lever
board carries the real settings switches and the command-policy
valve, terminal wells hold their liquid levels, the LSP antenna
blinks over its server box, the engine block hums at back-right
with a diagnostics orb above it, an hourglass drains at the
lead's side, a wall clock tracks the turn, and a gold courier
sprite perpetually crosses the floor. The cast are full figures
with faces — hearts tinted by health overhead, the current tool
in hand, satchels on the helpers, a speech bubble while they
think, speak or work, and a nameplate that carries the live
activity word (THINKING / SPEAKING / WORKING / ASLEEP). Sprites
downsample with distance but clamp to a readable minimum size,
game-style.

It is operable like a game: click/tap any object (jars cancel
running task trees, machines start/stop, levers flip real
persisted settings, the valve cycles policy, sheets and wells
focus their windows, lamps probe/pick models), or press
Ctrl+G for play mode — arrows/WASD orbit and tilt the camera,
+/− zoom, and Enter operates whatever sits under the centre
reticle. A one-line detail strip under the top frame names the
last object operated or inspected; inside the world, only the
nameplates carry letters. The scene renders at every width
outside the AV-81 gate — host instrumentation
(`system_scene_rows`), not a suite feature.

## Verification

`tests/avant_garde_faces.rs` plays full turns through the public
API — ponder → report → work → delegate → celebrate → proud —
plus failure/permission beats and tick-determinism. The core’s own
unit tests cover sub-agent casting/collapsing, notice re-trigger
guards, sleep-after-quiet, and new-chat reset behaviour. The
registry now spans AV-01…81.
