# Feature inventory index

Generated 2026-12-31 (America/Chicago) at local HEAD 5c4bfc8 plus dirty in-progress split/ai_horizon tree (docs-only commit; code tree not stomped).

- [features-completed.md](features-completed.md) — **391** entries
- [features-incomplete.md](features-incomplete.md) — **290** entries, each with what remains
- [features-not-started.md](features-not-started.md) — **351** entries

## Method
Evidence: docs/ultra-modern-editor.md ledger (UE-01..UE-620, all 620 parsed, none missing), docs/universal-structure-decipher.md (60 operations), src/commands.rs / src/core/registry.rs command inventory, code/tree state at audit (ai_horizon present, no command rows; split refactor dirty).

Classification honesty:
- Completed = ledger describes wired/live behavior, no partial names the item, live inputs (not zero-state).
- Incomplete = ledger partial names it, OR rounds 21-31 audit/governance spine pattern (ledger: panels show honest zero state until execution wiring feeds them), except UE-601/602 which compute live. Decipher engines with palette-only/gesture-pending state are incomplete.
- Not started = spec operations, ledger backlog candidates, approved wild ideas with no checked-in implementation; wiring follow-ups for incomplete items appear there as backlog lines and are cross-referenced.
- Uncertainty: per-item live verification on Windows is Michael's (no cargo test/check per cadence; tests written not run). A feature classified completed from ledger may still have defects found in his testing; a spine classified incomplete may have partial live seeding noted in its ledger text.
- Counts match list entries in each file. UE features appear exactly once across completed/incomplete.
