# Ludicrous AI features (L-01..L-20)

Twenty command-driven capabilities, all in the command palette
(Ctrl+Shift+P, search `AI L-`). Each runs a bounded deterministic
core end-to-end — command → real computation over your workspace →
visible report — with no model call required, so they work with the
small local ONNX model and get sharper when a custom provider drives
the agent around them. Nothing mutates your source files silently:
artifacts land in `.termed/ludicrous/`, mutating flows are
preview/approval-gated, and every invocation is sovereignty-logged
(unless disabled).

Settings: Settings → "Ludicrous…" rows (master switch, per-feature
disable list `L-02, L-17`, routing posture dropdown, budget cap,
timelines, memory decay, ghost completions, sovereignty log,
self-heal attempts). Every value is in-app configurable with
dropdowns/hints like the rest of Settings.

| ID | Feature | Core loop |
|---|---|---|
| L-01 | Intent Compiler | Goal → plan DAG (dependencies, checkpoints, rollback points), topo-validated, written to `.termed/ludicrous/intent-plan.{json,md}` for approval before any run |
| L-02 | Counterfactual Branching | Approaches (`a; b; c`) → parallel workspace snapshot timelines under `.termed/ludicrous/timelines/`; blank input diffs timelines vs workspace and ranks them |
| L-03 | Proof-Carrying Edits | Grades the current diff per file (evidence: tests present, introduced panic paths, diff size); writes `proof.json`; unverified edits flagged |
| L-04 | Semantic Time Machine | Query → ranked git history by meaning (token overlap + recency) with hashes to jump to |
| L-05 | Living Specification | Infers invariants/contracts from code+tests, reports drift (untested pub fns, removed asserts); writes spec |
| L-06 | Adversarial Twin | Attacks active file: panic paths, edge-case/fuzz inputs per signature, injection, unbounded allocation |
| L-07 | Cost/Latency Oracle | Prices a task (tokens/time/cost, local vs custom) under your budget cap; routing recommendation |
| L-08 | Memory Palace | `remember: X` / `forget: X` / query / list over `.termed/ludicrous/memory.jsonl` with provenance + decay |
| L-09 | Skill Forge | Mines repeated workflows (or takes a description) → proposed `SKILL.md` pending approval |
| L-10 | Whole-Repo Refactor | `old -> new` previews every word-boundary site per file; apply stays approval-gated |
| L-11 | Bug Oracle | Churn × complexity × past-fix mining → ranked defect heatmap |
| L-12 | Test Synthesizer | Property/fuzz test skeletons from signatures, mutation-kill scored, written to `.termed/ludicrous/generated_tests.rs` |
| L-13 | Dependency Surgeon | Cargo/npm/Python deps: wildcard/old-major flags, lockfile bloat, upgrade order (no network registry check) |
| L-14 | Performance Prophet | Hot-path anti-pattern scan (alloc/clone in loops, nested loops, sync IO) with gain class + fix |
| L-15 | Natural-Language Debugger | Symptom → ranked hypotheses, suspect files, bisect plan, probe suggestions |
| L-16 | Architecture Cartographer | Module graph, cycles, layering violations, blast radius for a module/file; writes graph |
| L-17 | Pair-Programmer Telepathy | Ghost completion candidates from workspace corpus with word/line/block accept splits |
| L-18 | Meeting-to-Code | Transcript → decisions, action items, acceptance criteria; writes tasks + plan |
| L-19 | Self-Healing Build | Runs the detected check command bounded (60s cap), parses errors, proposes minimal fixes (never auto-applies) |
| L-20 | Sovereignty Dashboard | Audit of ludicrous invocations by feature/destination; `wipe` deletes `.termed/ludicrous/` AI state only |

## Bounds and safety

- Scans cap files/bytes and skip `target/`, `.git/`, `node_modules/`.
- Git is read-only (`log`/`diff`); timelines are file snapshots, not
  worktree surgery.
- The only deletes are L-20 `wipe` (scoped to `.termed/ludicrous/`)
  and Memory Palace `forget:`.
- Self-Healing Build runs your project's check command with a hard
  time/output cap and proposes fixes; applying them is your call.
- Sovereignty log: `.termed/ludicrous/sovereignty.log`, one line per
  invocation (timestamp, feature, destination). Local cores send no
  data anywhere.
