# AV-83 — Ultra Luxe Demoscene

An elite demo-scene (64K-intro) repaint of the agent panel's
presentation rows: chrome sheens, scrolling copper bars, living
plasma fields, and a twinkling starfield — a 32K ultra-luxe view
of the system, layered over the AV-81 stage and AV-82 paper views.

Pure core: `src/avant/demoscene.rs` ·
Host wiring: `src/ui/agent_panel.rs` (`stage_rows`, `luxe_spans`,
`chrome_spans`, sheet headers, courier route) ·
Gate: `avant.allows("AV-83")` (default on)

## What gets the treatment

- **Copper header bar** — above the AV-81 stage rows, a full-width
  bar of `█` blocks in scrolling copper-list bands
  (`copper_color`), stamped with `✦ 32K ULTRA LUXE ✦` in chrome
  (`chrome_color`) at the centre. Hidden below 16 columns.
- **Stage rows** — faces wear a chrome sheen: a sine highlight
  races along the ramp as time passes (`chrome_color` per
  character). Role cues (name · cue) ride a dimmed plasma field
  (`plasma_color`), and the lead trails a scrolling starfield
  suffix (`sparkle_suffix`, seeded by the lead's name).
- **Courier route (AV-82)** — plasma-painted with the envelope in
  bold gold, plus a vectorball wake: dotted trail glyphs (`·`,
  then `.` — `trail_glyph`) fade behind the envelope over the
  cells it just crossed (`vectorball_height` gives the bounce
  phase for hosts that arc it).
- **Raster divider** — a copper gradient rule (`─` in
  `copper_color`) with a chrome `◆` heart closes the presentation
  stack above the transcript, whenever stage/route rows showed.
- **Readout strip** — under the divider: wall clock, 60 fps frame
  counter (`frame_counter`), and the rotating part name
  (`palette_name`: CHROME → PLASMA → COPPER → AURORA, 10 s each).
  The lead's starfield widens with activity (`sparkle_width`:
  3 idle → 11 busy).
- **Paper sheet headers (AV-82)** — the punched-hole header is
  painted per character from the plasma ramp. The phase is seeded
  by the file path (static), so cached entry rows stay stable —
  the AV-83 toggle is hashed into the entry-row cache key.

## What stays semantic

Diff sign glyphs keep their red/green (paper readability first),
the AV-81 expressions and cues are untouched, and translucent
panel backgrounds are unchanged — luxe frames the presentation
layer, it never recolours meaning. With AV-83 off, every row
renders exactly as AV-81/82 drew it.

## Core API (all pure functions of tick/x/y/seed)

- `gradient(stops, t)` — cyclic ramp interpolation, wraps cleanly.
- `chrome_color(tick, x)` — chrome ramp + racing sine highlight.
- `copper_color(tick, x, y)` — vertical copper-list bands.
- `plasma_value(x, y, tick)` / `plasma_color(...)` — four-wave
  interference field through the violet→magenta→ember→gold ramp.
- `sparkle_suffix(width, tick, seed)` — drifting `✦`/`✧` starfield.
- `dim_rgb(c, factor)` — clamped colour scaling.

## Tests

- `src/avant/demoscene.rs` unit tests: ramp wrap/lerp, chrome
  sweep, copper scroll, plasma bounds, starfield determinism.
- `tests/avant_garde_demoscene.rs`: registry span (83 features),
  ramp invariants through the public API, animation checks.
