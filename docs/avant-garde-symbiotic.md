# Avant-Garde Symbiotic — AV-61 … AV-80

Twenty further improvements continuing
[`docs/avant-garde.md`](avant-garde.md) (AV-01…20),
[`docs/avant-garde-2027.md`](avant-garde-2027.md) (AV-21…40), and
[`docs/avant-garde-everyday.md`](avant-garde-everyday.md) (AV-41…60).
The first sixty made the agent smarter and the day easier; these
twenty reach for *leverage* — places where a small deterministic
calculation, run over the whole workspace at once, changes what a
human/agent pair can safely do:

- **See the whole shape.** API-surface cartography, hermetic build
  replay, review triage, change narration, and a codebase tour
  director (AV-61…64, AV-73) turn "what changed and what depends on
  it" into explicit, checkable structure.
- **Mine what already happened.** Symbol archaeology, query-by-
  example edit mining, a living glossary, and an incident-log
  compressor (AV-65, AV-66, AV-71, AV-77) read the workspace's own
  history instead of asking it questions cold.
- **Optimise the coupled loops.** Anomaly detection, capacity
  packing, atomic commit splitting, an exact refactor portfolio,
  and a version-matrix solver (AV-67…70, AV-78) pick provably good
  plans instead of plausible ones.
- **Rescue the human moments.** Zero-result search rescue, event
  rules with cooldowns, selection algebra, pattern forging,
  chorded text, and transcript mining (AV-72, AV-74…76, AV-79,
  AV-80) soften the edges where editing actually happens.

Every feature is a pure, deterministic core in
[`src/avant/`](../src/avant/) with unit tests, gated by the existing
`avant.disabled` ids (no schema change), and registered in
`src/avant/mod.rs` (`FEATURES` now spans AV-01…80). None of them
duplicates the production AI runtime catalogued in
[`docs/ai-runtime.md`](ai-runtime.md): where a runtime capability is
nearest, the table below says exactly what is different.

## Distinction from everything already counted

| AV | Feature | Nearest prior item — and the difference |
|---|---|---|
| AV-61 | API Surface Cartographer | *Verification gates* check one change; the cartographer extracts normalised public declarations from Rust, TypeScript, and Python so whole-surface compatibility diffs (added/removed/breaking) are computable. |
| AV-62 | Hermetic Build Replay Planner | *DAG planning* schedules agent steps; this computes the affected build subgraph from changed inputs and emits a deterministic replay order, naming cycles and missing deps. |
| AV-63 | Review Triage Heatmap | *Review/test feedback* loops results to the agent; the heatmap scores changed files by churn, complexity swing, security sensitivity, and test coverage into reviewer bands. |
| AV-64 | Diff Narration Director | *Persistent conversations* store transcripts; the director turns structured change events into timed headline/chapter/detail narration scripts. |
| AV-65 | Code Archaeology Excavator | *Checkpoints* snapshot state; archaeology reconstructs one symbol's biography — first/last touch, active days, intent mix, dormancy gaps — from dated history. |
| AV-66 | Query-by-Example Edit Miner | *Query planning* retrieves content; the miner generalises one before/after edit into a template and replays it at analogous sites with captures intact. |
| AV-67 | Workspace Anomaly Sentinel | *Offline evaluation* scores models; the sentinel flags strange days in labelled metric series with median/MAD modified z-scores. |
| AV-68 | Capacity & Deadline Whittler | *DAG planning* orders agent work; the whittler packs whole human tasks into per-day minute budgets, EDF-first, and reports late/unschedulable work honestly. |
| AV-69 | Atomic Commit Splitter | *Dry-run patches* preview one patch; the splitter partitions tangled hunks into concern-sized commits with tests riding along and foundations first. |
| AV-70 | Refactor Portfolio Optimizer | *Trade-off sliders* (AV-06) explore two futures interactively; the optimizer exactly solves value-under-cost-and-risk knapsacks with deterministic tie-breaking. |
| AV-71 | Living Glossary Miner | *Provenance/citations* track sources; the glossary mines domain terms from identifiers and prose, folding camelCase/snake/plural variants into canonical entries. |
| AV-72 | Zero-Result Search Rescue | *Multi-query retrieval* fans out for the agent; rescue repairs a human's failed query with ranked reformulations (stopwords, identifier splits, singularisation, prefix). |
| AV-73 | Codebase Tour Director | *Skeleton reader* (AV-13) compresses one file; the director breadth-first walks the dependency graph from entry roots and reports missing/unreached stops. |
| AV-74 | Event Rule Daemon | *Audited/idempotent tools* govern agent actions; event rules are user-authored automations over editor events with path prefixes and per-rule cooldowns. |
| AV-75 | Selection Algebra | *Scoped permissions* bound ranges of authority; selection algebra does union/intersect/subtract/complement over half-open character ranges. |
| AV-76 | Pattern-by-Example Forge | *Adaptive decoding* shapes model output; the forge induces a variable-width matcher from same-length examples — literal where they agree, character classes where they vary. |
| AV-77 | Incident Log Compressor | *Review/test feedback* consumes failures; the compressor folds timestamped logs into counted minute/template bursts so an incident reads as a timeline. |
| AV-78 | Version Matrix Solver | *Model routing* picks one model; the solver finds the highest-rank compatible assignment of component versions covering required capabilities, with backtracking. |
| AV-79 | Chorded Text Engine | *Keymap Chord Planner* (AV-42) assigns bindings conflict-free; the chorded engine is the live decoder: press sets become text on lift, unmapped chords reported. |
| AV-80 | Transcript-to-Tasks Extractor | *Persistent conversations* keep agent dialogue; the extractor classifies meeting `Speaker: text` lines into tasks/decisions/questions and harvests owners and due hints. |

## Integration points (host wiring still to come)

- **Review surfaces** call AV-61/AV-63/AV-64 on every diff: breaking
  API changes block, risky files sort first, and the narration
  script voices the change summary.
- **Build/run actions** call AV-62 with the changed-input set from
  the source-control panel; AV-78 resolves component versions
  before a build starts.
- **Session and history views** call AV-65 (symbol timeline) and
  AV-73 (onboarding tour) from the explorer; AV-71 feeds the
  command palette's vocabulary.
- **Automation settings** expose AV-74 rules with cooldown editing;
  AV-75 powers multi-cursor commands in the editor.
- **Planning surfaces** call AV-68 for sprint/capacity views and
  AV-70 for quarterly refactor budgeting; AV-69 backs a "split
  commit" command in the source-control panel.
- **Diagnostics and search** call AV-67/AV-77 on logs and metrics,
  AV-72 inside the search box when a query returns nothing, and
  AV-76/AV-66 behind "match example" actions.
- **Input surfaces** call AV-79 for chorded keyboards and AV-80
  when a transcript is pasted into a note.

## Verification

Each core ships with its own unit tests in its module, and
`tests/avant_garde_symbiotic.rs` covers every feature through the
public API: surface diffing, replay ordering and cycle reporting,
triage ranking, narration timing, excavation counts, edit transfer,
anomaly isolation, capacity lateness, lossless commit partitioning,
exact portfolio selection, glossary folding, query rescue, tour
gaps, cooldown boundaries, range algebra, forged patterns, log
burst compression, solver backtracking, live chord decoding, and
transcript harvesting. Registry tests in `src/avant/mod.rs` and the
three earlier avant-garde suites assert the suite now spans exactly
eighty-one features (AV-01…AV-81), and `Preferences::validate` accepts
the new ids through the same `by_id` lookup it already used.
