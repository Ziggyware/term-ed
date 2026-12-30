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
- **Paper sheet headers (AV-82)** — the punched-hole header is
  painted per character from the plasma ramp. The phase is seeded
  by the file path (static), so cached entry rows stay stable —
  the AV-83 toggle is hashed into the entry-row cache key.
- **Courier route (AV-82)** — the route is plasma-painted and the
  travelling envelope renders bold gold `(255, 214, 64)`.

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
