# Avant-Garde Everyday — AV-41 … AV-60

Twenty further improvements continuing
[`docs/avant-garde.md`](avant-garde.md) (AV-01…20) and
[`docs/avant-garde-2027.md`](avant-garde-2027.md) (AV-21…40). Where
the first forty sharpened the agent, these twenty hand capability
back to the person at the keyboard:

- **Your hands, your bindings.** Macros, a conflict-checking keymap
  planner, stroke commands, voice grammar, a clipboard ring, and a
  real snippet engine (AV-41…47, AV-50) turn one-off effort into
  reusable, user-owned workflow.
- **Your memory, your notes.** Anchored notes that follow edits,
  `[[wiki-links]]`, spaced-repetition cards, a reading queue, and
  an opt-in reading lens (AV-44, AV-48, AV-49, AV-52, AV-55) keep
  knowledge where the user put it.
- **Your time, your projects.** A capture inbox, focus sprints,
  safe batch renames, release-note composition, named tabsets,
  worktree switching, and link harvesting (AV-53, AV-54,
  AV-56…60) remove the small frictions that tax a working day.

Every feature is a pure, deterministic core in
[`src/avant/`](../src/avant/) with unit tests, gated by the existing
`avant.disabled` ids (no schema change), and registered in
`src/avant/mod.rs` (`FEATURES` then spanned AV-01…60, now AV-01…80).

## Distinction from everything already counted

| AV | Feature | Nearest prior item — and the difference |
|---|---|---|
| AV-41 | Personal Macro Deck | *Audited/idempotent tools* govern agent calls; macros are the user's own named command sequences with `${variable}` holes. |
| AV-42 | Keymap Chord Planner | *Scoped permissions* authorise actions; the planner canonicalises chord spellings/sequences and reports conflicts and shadows. |
| AV-43 | Stroke Command Pad | *Sticky modifiers* (in `app::StickyMods`) fake held keys on touch; the pad recognises whole drawn gestures, direction included. |
| AV-44 | Reading Lens | *Skeleton reader* (AV-13) chooses which symbols to show; the lens changes how shown text is rendered. |
| AV-45 | Voice Command Grammar | *Dwell-to-invoke* (AV-20) infers intent from cursor rest; voice matches explicit spoken templates with slots. |
| AV-46 | Smart Clipboard Ring | `crate::clipboard` holds one register; the ring is typed, deduplicated history with context-aware paste choice. |
| AV-47 | Snippet Engine | The LSP expander handles server snippets only; this is the user-owned grammar: defaults, mirrors, `$0`, variables. |
| AV-48 | Anchored Notes | *Presence ghosts* (AV-19) are ephemeral; anchored notes are durable annotations maintained under edits. |
| AV-49 | Personal Knowledge Links | *Cross-project pollination* (AV-15) moves patterns between repos; links connect the user's own notes. |
| AV-50 | Frecency Ranker | *Query planning* retrieves content; frecency reorders known palette items by decaying habit. |
| AV-51 | Error Translator | *Review/test feedback* loops into the agent; the translator speaks to the human reading the terminal. |
| AV-52 | Spaced Recall Deck | *Apprenticeship* (AV-09) fades agent explanations; the deck schedules the user's own flashcards. |
| AV-53 | Capture Inbox | The agent session scratchpad is turn memory; the inbox captures and triages the user's fleeting intent. |
| AV-54 | Focus Sprint | *Flow-State Guard* (AV-08) senses typing passively; a sprint is an explicit user-set timebox. |
| AV-55 | Reading Queue | The link graph (AV-49) connects finished notes; the queue sequences unread material with estimates. |
| AV-56 | Batch Rename Planner | *Symbol rename* edits code references; this plans filesystem renames with cycle-safe ordering. |
| AV-57 | Release Composer | The git-info plugin shows status; the composer turns commit subjects into grouped release notes. |
| AV-58 | Named Tabsets | Built-in session restore remembers one last context; tabsets are many deliberate named contexts. |
| AV-59 | Worktree Switchboard | *Checkpoints* snapshot buffers; worktrees are git's own branch-per-checkout trees. |
| AV-60 | Context Link Harvester | AV-49 parses `[[links]]` in notes; the harvester extracts URLs/paths/file:lines from arbitrary prose and logs. |

## Hands, Voice & Text

### AV-41 Personal Macro Deck (`src/avant/macros.rs`)
Named sequences of (command, arg-template) steps. `required_variables`
discovers `${name}` holes sorted; `validate` checks the name, steps,
known commands, and unterminated holes; `expand`/`plan_with_repeats`
substitute values (missing variables are errors naming the variable)
into a concrete replay plan. Macros are data the user owns —
exportable and editable. Host: a macro palette/recorder over
`crate::commands::COMMANDS`.

### AV-42 Keymap Chord Planner (`src/avant/keymap.rs`)
Chords are canonicalised per step — lowercase, modifiers in fixed
order, spaces around `+` ignored, whitespace separating sequence
steps — so `Ctrl+K`, `k+ctrl`, and `CTRL+k` coincide, and `ctrl+k`
is detected as shadowing `ctrl+k s`. `find_conflicts` and
`find_shadows` report action pairs; `suggest` picks the cheapest
unblocked candidate chord by a finger-travel cost model (home row
cheap, modifier stacks and number rows expensive). Host: the
keybinding settings surface.

### AV-43 Stroke Command Pad (`src/avant/gestures.rs`)
$1-style recognition with a deliberate twist: translation and scale
are normalised out and strokes are resampled equidistantly, but
orientation and traversal direction are preserved — a rightward
flick (`next`) and a leftward flick (`previous`) are different
commands, which classic rotation-invariant $1 would conflate.
Templates are the user's own drawings, matched by mean normalised
distance with a rejection threshold. Host: touch/trackpad input in
`src/app.rs`, complementing `StickyMods`.

### AV-45 Voice Command Grammar (`src/avant/voice.rs`)
Transcripts are normalised (case folded, fillers like "um"/"please"
dropped, edge punctuation trimmed while paths survive) and matched
against templates with `{slot}`, terminal `{rest}`, and `(optional)`
tokens via backtracking. Thirteen built-ins ship (`goto.definition`,
`rename.symbol`, `open.file`, …) and `parse_with` accepts
user-extended grammars. The host owns the microphone/ASR and maps
intents to commands.

### AV-46 Smart Clipboard Ring (`src/avant/clipboard_ring.rs`)
Every copy is classified (code / path / URL / numbers / text),
deduplicated by trimmed content with move-to-front on re-copy, and
capped. `paste_candidate` prefers code clips for code files and
text clips for prose; `transform` reshapes a clip (trim, sort,
dedupe, reverse lines) before it lands. Sits above the single
register in `crate::clipboard`, which remains the OS transport.

### AV-47 Snippet Engine (`src/avant/snippets.rs`)
The VS Code snippet grammar's core: `$1` tabstops, `${1:default}`
placeholders, mirrored stops that edit together
(`apply_tabstop_edit`), `$0` as the final stop, `$NAME`/`${NAME}`
host variables, and `\$` escaping. Expansion returns text plus
byte-range tabstops in Tab-walk order. Host: snippet insertion UI
and the `completion_snippets` intellisense path.

### AV-50 Frecency Ranker (`src/avant/frecency.rs`)
Frequency × recency-decay scoring (each use contributes
`0.5^(age/half_life)`) over host-supplied logical ticks, with
name-tie-broken ranking and pruning of decayed items. Feed it
command invocations, saved searches, or file opens; the palette
stays explainable ("used 14 times, last yesterday").

## Notes, Memory & Reading

### AV-44 Reading Lens (`src/avant/reading.rs`)
An opt-in rendering profile: emphasise a configurable fraction of
each word's leading characters (`**markers**` for the renderer to
bold) and optionally insert blank lines at a cadence — without ever
disturbing the underlying whitespace. Framed honestly: controlled
studies through 2026 find no reliable speed or comprehension gain
for skilled readers from word-beginning emphasis, and dyslexia
evidence is unproven — so the lens is a preference surface, never a
medical claim.

### AV-48 Anchored Notes (`src/avant/anchored.rs`)
Margin notes anchored to lines. Insertions above push a note down,
deletions above pull it up, and a deletion covering the annotated
line orphans the note explicitly (prunable, listed last) instead of
silently repointing it at unrelated code. The notebook scopes edits
per file and lists notes in line order. Host: margin annotations in
the editor view.

### AV-49 Personal Knowledge Links (`src/avant/links.rs`)
Parses `[[Target]]` and `[[Target|label]]` links (first-seen order,
deduplicated, unclosed `[[` ignored) and builds the graph:
outbound links, backlinks, broken links (a to-write list in
disguise), and orphan notes. Duplicate titles merge. Host:
note navigation and "what links here" panels.

### AV-52 Spaced Recall Deck (`src/avant/recall.rs`)
Flashcards for the codebase: prompt/answer pairs graded
`Again/Hard/Good/Easy` and rescheduled SM-2-style (1 day, then 6,
then ease-scaled; lapses reset and lower ease toward the 1.3 floor;
`Easy` grants a ×1.3 interval bonus). Due queues order by
overdueness then hardness; `forecast` projects the next days'
review load. Days are logical host time, so decks are fully
deterministic. Host: drop-in study surface over notes/code facts.

### AV-55 Reading Queue (`src/avant/reading_queue.rs`)
The later-list with a metabolism: files, URLs, and books with
`estimate_minutes` (words ÷ wpm) sizing, progress fractions that
finish items at 1.0, manual promotion, and `suggested` ordering by
priority then shortest-remaining. Source-trimmed deduplication
keeps one copy of each intended read.

## Capture, Focus, Files & Contexts

### AV-53 Capture Inbox (`src/avant/inbox.rs`)
One-keystroke capture of any fragment; shape heuristics guess the
kind (task/snippet/link/question/note) and priority; duplicate
open captures collapse. Triage order is priority, then due day,
then age — with snoozing to hide items until a chosen day and
`destination()` naming where each kind belongs. Host: a capture
tray keybinding and triage panel.

### AV-54 Focus Sprint (`src/avant/focus.rs`)
The user's own timebox: named task, work/break cycle lengths
(clamped sane), a phase state machine that rolls across boundaries
on logical `tick(minutes)` emitting `BreakStarted`/`WorkStarted`/
`SprintComplete` events, zero-break fast-forward, and verbatim
distraction parking (trimmed, deduplicated) to review after the
sprint. Host: status-bar sprint chip; distractions can hand off to
the AV-53 inbox.

### AV-51 Error Translator (`src/avant/errtranslate.rs`)
Maps the diagnostics users actually hit — rustc codes (E0308 type
mismatch, E0425 unknown name, E0599 missing method, E0382 moved
value), permission/connection failures, 404s, panics, OOM kills,
missing files — to a plain summary plus one concrete next action,
extracting the bracketed code (past decoy `[INFO]` tags) and the
`file.rs:line` location. Unknown diagnostics degrade to the honest
"fix the first error; the rest cascade" strategy.

### AV-56 Batch Rename Planner (`src/avant/rename.rs`)
Plans (from → to) filesystem renames against the existing path set:
chains execute destination-first, cycles detour through a
collision-free `.termed-tmp-N` name, and no-ops are skipped while
duplicate sources/destinations, missing sources, and overwrites of
unmoved files are reported with no steps emitted. Case-folded
comparison matches the host filesystem's rules. Host: explorer
batch operations; content is never touched.

### AV-57 Release Composer (`src/avant/releases.rs`)
Parses Conventional Commits (`type(scope)!: description`), groups
them in release order (Features, Bug Fixes, Performance, …),
lifts breaking changes into their own section exactly once, keeps
unparseable subjects verbatim under *Other*, and renders Markdown
with short hashes. `suggest_bump` derives the semver bump
(breaking → Major, feature → Minor, else Patch).

### AV-58 Named Tabsets (`src/avant/tabsets.rs`)
Snapshots (path, cursor, pinned) plus the active tab, under a
name, in a library with duplicate-path collapsing. `plan_restore`
filters to files that still exist, reports the missing, falls back
the active tab sensibly, and — in `Replace` mode — lists what
would close. `diff` compares two sets. This generalises the
single automatic session restore into many deliberate contexts.

### AV-59 Worktree Switchboard (`src/avant/worktrees.rs`)
Parses `git worktree list --porcelain` (branch short names,
detached, bare, locked/prunable reasons), finds the current tree
slash-tolerantly, lists switchable trees (never bare or prunable,
current first), flags prune-safe cleanup candidates (prunable and
unlocked), detects duplicate branch claims, and plans
`git worktree add` argv with path/branch collision checks. Host:
a worktree switcher that opens the chosen folder as the workspace.

### AV-60 Context Link Harvester (`src/avant/harvest.rs`)
Scans arbitrary text — logs, transcripts, docs — token by token and
classifies URLs, `file:line[:col]` references (including Windows
paths), bare paths, and emails. Targets deduplicate with
occurrence counts (file:line entries stay distinct per line),
carry first-occurrence line/column, and sort most-frequent first.
Host: "open target" menus and jump-to-definition from prose.

## How AV-41…60 compose

- **Teach it once:** AV-50 notices a repeated command pattern →
  AV-42 suggests a free chord for it → AV-41 records the sequence
  as a macro → AV-45 gives it a spoken phrase and AV-43 a drawn
  stroke. The user's shortcuts, in the user's hands.
- **Capture → knowledge:** AV-53 catches a thought mid-task →
  AV-55 queues the linked reading → AV-48 anchors the note that
  results → AV-49 links it into the graph → AV-52 turns its key
  facts into recall cards, with AV-44 making the reading itself
  easier on the eyes.
- **A planned day:** AV-54 runs the sprint; distractions park into
  AV-53 instead of breaking focus; AV-58 restores the right tabset
  for each context block; AV-50 keeps the palette ranked by the
  day's actual habits.
- **Project housekeeping:** AV-60 pulls jump targets out of a log →
  AV-51 explains the error it came from → AV-59 switches to the
  worktree for the fix → AV-56 renames the handful of files safely
  → AV-57 composes the release notes from the commits that landed.

## Configuration

No schema change: AV-41…60 obey the existing `avant` section —
`enabled` master switch and `disabled: ["AV-41", …]` per-feature
ids (validated against the registry, AV-01…80). Numerical
parameters (reading rates, match thresholds, cycle lengths) are
host-supplied per call, matching how the cores stay I/O-free.

## Status

Implemented in this change: the twenty cores above with unit tests,
registry extension to eighty features, public-API integration tests
(`tests/avant_garde_everyday.rs`), and count updates in the
AV-01…20 and AV-21…40 suites. Host wiring (macro palette,
keybinding settings, touch strokes, ASR hookup, clipboard ring UI,
margin notes, capture tray, sprint chip, explorer batch rename,
worktree switcher, tabset switcher) consumes these cores from the
points listed per feature. As before, the authoring sandbox had no
Rust toolchain: verification was tree-sitter syntax checking plus
hand-traced numeric/logic mirrors of the riskiest expectations
(SM-2 intervals, sprint phase rolls, rename cycle ordering,
gesture normalisation) — `cargo test` should be run in CI.
