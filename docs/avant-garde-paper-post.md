# AV-82 — Paper Post Couriers

The transcript as a paper trail. Doc edits are filed on ruled
sheets, user messages arrive as paper slips, and delegated
sub-agents become couriers hauling an envelope from the post to
the lead.

Pure core: `src/avant/paper_post.rs` ·
Host wiring: `src/ui/agent_panel.rs` (`entry_rows`, `build_rows`) ·
Gate: `avant.allows("AV-82")` (default on; disable via
Settings → Avant-garde → `AV-82`)

## The sheet view (doc edits)

When a tool card carries diffs and AV-82 is on, each diff renders
as one sheet of ruled paper instead of the classic tinted rows:

- **Header strip** — punched binder holes (`○○○`), a pixel tape
  tab, and the file path on a ruled tail (`sheet_header`).
- **Red margin rule** — a `║` column in the error colour down the
  left edge (`MARGIN_GLYPH`), dimmed on continuation lines.
- **Red/green lines** — the `+`/`−` sign glyphs are bold
  success/error, the line text is tinted toward its diff colour,
  and rows alternate two paper tones like ruled lines.
- **Stamp footer** — `✎ filed: +N −M · #a1b2` counts the shown
  lines (`sheet_footer`) plus a 4-hex archival hash of the path
  (`sheet_stamp`); the existing "… N more changed lines" note
  still follows when a diff is truncated. Margin rows carry
  sheet line numbers (` 1 `, ` 2 `, …) before the rule.

Click targets are unchanged: every sheet row still opens the file.

## Paper slips (user messages)

The first row of each user message is headed by an `✉` envelope
glyph — the slip entering the post — ahead of the existing accent
bar. Agent replies are the lead's own hand, unchanged.

## Courier route (sub-agents handling messages)

While delegated sub-agents exist, a route row rides under the
AV-81 stage rows:

```
⌂ post ──▸ helper ──▸ termed
```

The envelope `✉` travels leg by leg (post → each courier → lead,
1.4 s per leg, looping) while any delegate is running; couriers
that have finished leave the envelope resting at the lead —
delivered. Each courier wears a satchel glyph after their name
(`▣` while carrying, `▢` once filed — `SATCHEL_CARRYING` /
`SATCHEL_DONE`), and delivery bursts: on the final approach and
while resting at the lead, twinkling `✦`/`✧` sparkles stamp into
the ruled line around the envelope (separator chars only — stop
labels are never overwritten). The row is built fresh every frame from the delegate
cards (name + running state), so it animates with the panel tick
and needs no cache. It appears independently of AV-81 and hides
below 24 columns, on `NoAgent`/`Failed` states, and whenever
there are no couriers.

## Cache note

Entry rows are cached per fingerprint (`entry_rows_key` in the
panel). The AV-82 toggle is hashed into that key, so switching
the feature off/on rebuilds every entry segment in the classic
rendering. The courier route row is not cached (it carries the
live tick).

## Tests

- `src/avant/paper_post.rs` unit tests: header exact-width and
  truncation, stamp counts, route absence without couriers,
  envelope travel order + delivered rest position, determinism.
- `tests/avant_garde_paper.rs`: registry span (82 features,
  AV-82 gate + validation), sheet invariants, route animation.
