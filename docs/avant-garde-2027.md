# Avant-Garde 2027 — AV-21 … AV-40

Twenty further improvements, of research grade as of 1 January 2027,
continuing [`docs/avant-garde.md`](avant-garde.md) (AV-01…20). They are
chosen against what 2026 evidence says is actually missing:

- **Localisation is the coding-agent bottleneck.** 2026 studies of
  frontier repair agents find fault-localisation success ranging from
  ~40% to ~75% by agent, with failed repairs consuming 33–440% more
  tokens — and agents operating with primitive tooling, lacking
  debuggers and program analysers entirely. Repository-level semantic
  context lifts weaker agents by ~21%. AV-23…28 and AV-38 are that
  missing instrument panel, built into the editor.
- **On-device inference is memory-bound, not FLOP-bound.** KV cache
  grows linearly with context and can exceed the weights; 2026 work
  converges on paged allocation, per-layer adaptive bit budgets
  (EvolKV-style), adaptive KV quantisation controllers, and
  asymmetric precision — while native 1.58-bit models change what
  "fits" means. AV-21, AV-22 and AV-39 are termed-local versions of
  that stack, aimed at its ONNX server and 0.5B-class defaults.
- **Small local models need structure more than scale.** Guided/
  constrained decoding, train-on-own-successes (rejection sampling),
  and preference harvesting from signals the user already emits
  (AV-22, AV-35, AV-32) close the gap without a datacenter.

Every feature is again a pure, deterministic core in
[`src/avant/`](../src/avant/) with unit tests, gated by the existing
`avant.disabled` ids (no schema change), and registered in
`src/avant/mod.rs` (`FEATURES` then spanned AV-01…60 (now AV-01…80) with AV-41…60 in
[docs/avant-garde-everyday.md](avant-garde-everyday.md)).

## Distinction from everything already counted

| AV | Feature | Nearest prior item — and the difference |
|---|---|---|
| AV-21 | Paged KV Cache Allocator | *Model routing* picks a model; this allocates KV blocks (refcounted, CoW) for the running one. |
| AV-22 | Constrained-Decoding Mask Compiler | *Adaptive sampling* draws from a distribution; masks define which tokens are legal at all. |
| AV-23 | Equality-Saturation Engine | *DAG planning* orders tasks; e-graphs saturate expression equivalence and extract the cheapest form. |
| AV-24 | Type-Directed Synthesis | *Query planning* retrieves; this constructs programs by type inhabitation. |
| AV-25 | Delta Debugging (ddmin) | *Evaluation* scores outputs; ddmin minimises failing inputs against an oracle. |
| AV-26 | Invariant Miner | *Verification gates* block runs; mining proposes facts and blocks nothing. |
| AV-27 | Interval Interpreter | *Verification gates* again — this is editor diagnostics from provable ranges, not run permits. |
| AV-28 | Dependency Lens (slice + taint) | *Skeleton reader* (AV-13) folds by guessed importance; slices/taint are dependency-exact dataflow facts. |
| AV-29 | RGA CRDT | *Polyphony* (AV-18) coordinates writers; the CRDT is the convergence kernel underneath. |
| AV-30 | Contract-Net Auction | *Supervision profiles* delegate by rule; auctions assign by bid, at second price. |
| AV-31 | Digital Pheromones | *Prognostics* (AV-11) forecasts files; pheromones are a writable signalling medium with evaporation. |
| AV-32 | Bradley–Terry Harvest | *Apprenticeship* (AV-09) models user skill; BT learns user *taste between alternatives*. |
| AV-33 | Conformal Sets | *Evaluation* measures; conformal wraps any scorer in a finite-sample coverage guarantee. |
| AV-34 | DPP Selection | *Serendipity* (AV-10) scores items independently; DPP optimises the set's joint determinant. |
| AV-35 | RFT Trace Harvester | *Dreaming* (AV-05) mines text recipes; harvesting emits weighted training pairs with a deduped split. |
| AV-36 | Intent Merge | *Polyphony* avoids collisions; intent merge reconciles them at symbol granularity. |
| AV-37 | Move-Aware Diff | The AEP line differ renders hunks; this detects moved-and-edited lines beneath it. |
| AV-38 | Ochiai Localizer | *Review/test feedback* judges proposed fixes; SBFL ranks suspicion in existing code pre-fix. |
| AV-39 | Mixed-Precision Bit Planner | *Model routing* picks the model; this allocates bits per layer inside it. |
| AV-40 | Federated zCDP Accountant | *Redaction* removes known secrets; DP accounting bounds total information release. |

## Frontier Inference

### AV-21 Paged KV Cache Allocator (`src/avant/paged_kv.rs`)
Fixed-size block pool: lowest-id-first allocation, atomic
`alloc_many`, refcounted sharing, full-block content-hash
registration for prefix reuse (`lookup`), and copy-on-write `write`
so AV-01 futures / speculative branches share prefix blocks until
they diverge. Partial blocks can neither register nor append while
shared. Host: `src/local_server.rs` pool management.

### AV-22 Constrained-Decoding Mask Compiler (`src/avant/constrained.rs`)
Grammar → DFA builder (`Matcher` classes, deterministic build) with
per-state `allowed_ranges`, whole-string `accepts`, and `vocab_mask`
(first-char token filtering — the guided-decoding hook). Ships
`aep_header_dfa()` for AEP patch lines (`<op> <path>:<line>`).
Host: ONNX server sampling loop + AEP/tool-call emission.

### AV-39 Mixed-Precision Bit Planner (`src/avant/bitplan.rs`)
Per-layer ladder allocation (e.g. 16→8→4→2) under memory and
quality-loss budgets: start top-rung, downgrade by cheapest
quality-per-MB-saved, quality budget hard, memory best-effort.
Memory model `Σ params_m × bits / 8` MB. Host: model-load path in
`src/local_server.rs` / ONNX config.

## Program Science

### AV-23 Equality-Saturation Engine (`src/avant/egraph.rs`)
Interned term arena + union-find classes; `saturate` applies
identity/constant/commutativity/associativity/double-negation as
unions to a fixpoint; `extract` returns the cheapest rendering
(positive costs, cycle-guarded, memoised). Host: `src/code_intel.rs`
expression simplification and refactor search.

### AV-24 Type-Directed Component Synthesis (`src/avant/synthesis.rs`)
Bottom-up inhabitation by size with composition-of-sizes
distribution across arguments, per-(type,size) pruning to the
cheapest few, cost-ordered solutions. Host: editor "fill hole /
complete from helpers" over the workspace's own functions.

### AV-25 Delta Debugging (`src/avant/ddmin.rs`)
Zeller–Hildebrandt ddmin over any cloneable item list with a host
oracle: chunk removal, chunk-alone trials, granularity doubling —
1-minimal results, non-failing input returned unchanged by
contract. Host: agent failure traces, test minimisation commands.

### AV-26 Invariant Miner (`src/avant/invariants.rs`)
Per-point samples → Constant/Range/NonZero/Positive with support
and confidence; pairwise samples → AlwaysEqual/Less/LessOrEqual.
Sorted, deterministic output for assertions and agent facts.
Host: trace collection in supervision + code-intel facts.

### AV-27 Interval Abstract Interpreter (`src/avant/intervals.rs`)
Straight-line IR (`Copy/Add/Sub/Mul/Div` over consts/vars) with
sound interval propagation; warnings for div-by-zero-possible,
i32-overflow (clamped), unknown variables (→ top). Host: editor
diagnostics over extracted statement blocks.

### AV-28 Dependency Lens (`src/avant/dependency.rs`)
One def/use graph: backward slice (influence), forward slice
(impact), and flow-sensitive taint (sources→sinks, clean
reassignment clears). Host: editor slice/taint commands, agent
blast-radius queries.

### AV-38 Spectrum Localizer (`src/avant/sbfl.rs`)
Ochiai `ef/sqrt(tf·(ef+ep))` per line over execution spectra;
lines covered only by passing tests are unranked; empty when no
failures. Host: localise-then-repair flow in the agent loop.

## Collective Intelligence

### AV-29 RGA CRDT (`src/avant/crdt.rs`)
Nodes keyed by `(counter, actor)`, parented to insertion
predecessors, tombstone deletes; materialisation is a deterministic
DFS (siblings descending) — identical op sets render identically
in any arrival order. Host: multi-device buffer sync.

### AV-30 Contract-Net Auction (`src/avant/auction.rs`)
Sealed bids scored `w_cap·capability − w_load·load − w_price·price`
with a reserve; winner pays the runner-up score (second-price
lite), ties by agent id. Host: A2A/supervision assignment in
`src/automation.rs` / `src/a2a.rs`.

### AV-31 Digital Pheromones (`src/avant/pheromone.rs`)
`deposit`/`penalise`/`decay` (evaporation with pruning at 1e-4)
over a path→strength map; `bias` re-ranks host scores by
`score + w·strength`, `strongest(k)` for introspection. Host:
router biases in automation and file-open heuristics.

### AV-32 Bradley–Terry Harvest (`src/avant/preference.rs`)
Online pairwise gradient updates from (winner, loser) outcomes;
`expected(a,b)` for acceptance prediction, `ranking()` for taste
order. Host: patch accept/reject/review signals.

### AV-35 RFT Trace Harvester (`src/avant/harvester.rs`)
Success-only filtering, normalised duplicate merging, efficiency
quality `1/(1+0.05·steps)`, quality-sorted pairs, deterministic
djb2-bucket train/eval split (no trace straddles both). Host:
on-device adapter training data from supervision traces.

### AV-40 Federated zCDP Accountant (`src/avant/federated.rs`)
Additive-ρ budget with atomic refusal, `(ε,δ)` conversion
`ε = ρ + 2√(ρ·ln(1/δ))`, `sigma_for` (Δ/√(2ρ)), clipping, Laplace
(inverse-CDF from host entropy) and Gaussian release helpers.
Host: cross-device statistic/skill sharing.

## Guarantees & Reconciliation

### AV-33 Conformal Prediction Sets (`src/avant/conformal.rs`)
Split-conformal quantile at `ceil((n+1)(1−α))`, `includes`,
`empirical_coverage`, order-preserving `prediction_set`. Host:
wrap Jev scores / triage scores with stated-level guarantees.

### AV-34 DPP Diverse Selection (`src/avant/dpp.rs`)
Kernel `L = q_i·q_j·cos(f_i,f_j)`; greedy MAP by determinant
(Gaussian elimination), stopping at determinant collapse. Host:
diverse test/patch/review shortlists.

### AV-36 Intent Merge (`src/avant/intent_merge.rs`)
Three-way merge over symbol→body maps: pass-through, one-sided
wins, convergent identical changes, clean deletes; divergent edits
conflict (optionally resolved Ours/Theirs). Host: landing agent
output on moved-on buffers, lane-collision repair after AV-18.

### AV-37 Move-Aware Diff (`src/avant/movediff.rs`)
Exact matches consumed first (per-text queues), leftovers matched
by greedy token-Jaccard assignment ≥ threshold → moves with
original indices; residue is honest add/remove. Host: AEP diff
presentation (`src/aep/diff.rs`).

## How AV-21…40 compose with AV-01…20

- **Inference stack:** AV-06 sliders choose posture → AV-01 futures
  fork → AV-21 shares their KV blocks copy-on-write → AV-22 masks
  every future's patch lines to grammatical ones → AV-39 decides
  the precision AV-21's pool must hold.
- **Program-science loop:** AV-38 localises → AV-28 slices the
  blast radius → AV-26 states invariants the fix must preserve →
  AV-25 minimises the reproducer → AV-23/AV-24 generate candidate
  simplified/synthesised forms.
- **Collective loop:** AV-31 trails bias routing → AV-30 auctions
  contested tasks → AV-32 learns taste from outcomes → AV-35
  harvests successes into training pairs → AV-40 budgets what may
  leave the device; AV-29 keeps buffers converging throughout.
- **Guarantees:** AV-33 wraps scores, AV-34 diversifies shortlists,
  AV-36/AV-37 reconcile and explain what concurrent work did.

## Configuration

No schema change: AV-21…40 obey the existing `avant` section —
`enabled` master switch and `disabled: ["AV-21", …]` per-feature
ids (validated against the registry, now AV-01…40). Numerical
parameters (block size, ladder, budgets, thresholds) are
host-supplied per call, matching how the cores stay I/O-free.

## Status

Implemented in this change: the twenty cores above with unit tests,
registry extension to forty features, public-API integration tests
(`tests/avant_garde_2027.rs`), and count updates in the AV-01…20
tests. Host wiring (local server pools/masks, code-intel commands,
automation auctions/trails, sync transport) consumes these cores
from the points listed per feature. As before, the authoring
sandbox had no Rust toolchain or crates.io access: verification was
tree-sitter syntax checking plus numeric mirror checks of the
riskiest expectations (ddmin, CRDT order, DPP determinants,
conformal indices, harvester split) — `cargo test` should be run
in CI.
