# Feature inventory index

Generated 2026-12-31 (America/Chicago) at local HEAD 5c4bfc8 plus dirty in-progress split/ai_horizon tree (docs-only commit; code tree not stomped).

- [features-completed.md](features-completed.md) — **451** entries
- [features-incomplete.md](features-incomplete.md) — **249** entries, each with what remains
- [features-not-started.md](features-not-started.md) — **351** entries

## Method
Evidence: docs/ultra-modern-editor.md ledger (UE-01..UE-620, all 620 parsed, none missing), docs/universal-structure-decipher.md (60 operations), src/commands.rs / src/core/registry.rs command inventory, code/tree state at audit (ai_horizon present, no command rows; split refactor dirty).

Classification honesty:
- Completed = ledger describes wired/live behavior, no partial names the item, live inputs (not zero-state).
- Incomplete = ledger partial names it, OR rounds 21-31 audit/governance spine pattern (ledger: panels show honest zero state until execution wiring feeds them), except UE-601/602 which compute live. Decipher engines with palette-only/gesture-pending state are incomplete.
- Not started = spec operations, ledger backlog candidates, approved wild ideas with no checked-in implementation; wiring follow-ups for incomplete items appear there as backlog lines and are cross-referenced.
- Uncertainty: per-item live verification on Windows is Michael's (no cargo test/check per cadence; tests written not run). A feature classified completed from ledger may still have defects found in his testing; a spine classified incomplete may have partial live seeding noted in its ledger text.
- Counts match list entries in each file. UE features appear exactly once across completed/incomplete.

Update 2026-12-31 (round 32 finish-incomplete): UE-621..640 ai_horizon wired end-to-end (commands + registry + dispatch + live inputs), moved from incomplete (1 grouped entry) to completed as 20 entries. Counts now completed 411 / incomplete 289 / not-started 351.
Purge 2026-12-31 (round 32): removed 2 provably dead functions (ai_decipher::silhouette_lines, superseded by annotated_silhouette_lines; ai_spine proposes_edits, zero callers) and fixed 1 duplicate command slug (ai.spec-mining -> ai.spec-mining-to-property-tests for AiSpecMining). Audit carry-over: 19 zero-caller decipher engines (incomplete-feature engines, wire-or-delete next rounds), 15 test-only pub fns, 21 no-op AI settings rows / 22 unconsumed config fields in 5 subconfigs (Autonomy/Verification/Budget/Trajectory/Context) — settings surgery queued, not done this round. No functional feature removed; no file emptied.
Update 2026-12-31 (round 33 finish-incomplete): UE-409/410/411/429/430/431/449/450/451/469/470/471/489/490/491/509/510/511/529/530 MCP spines live-wired via new shared-core `src/core/ai_live_mcp.rs` (hub inventory, config ceilings, persisted .termed/ baseline+ledger+meter+feed+decision-log+cache store with atomic rotation/quarantine), moved incomplete -> completed. Counts now completed 431 / incomplete 269 / not-started 351.
Purge 2026-12-31 (round 33): removed 1 fake-static function (ai_frontier::CapabilityMatrix::standard, the hardcoded capability rows; test retargeted to constructed matrix) and 1 superseded duplicate pair (mcp_hub PromptCommand + Hub::prompt_commands, strict subset of prompt_menu_entries; test retargeted). Wired 3 provably zero-caller useful functions instead of deleting (Hub::prompt_menu_entries + validate_prompt_args into the prompts panel, AuthorityCeiling::to_authority into ceiling panels). Settings wired: sampling budget/per-server override/allowlist/approval + AI token cap now consumed by UE-431/451/471/490 (were among the 21 no-op AI settings rows; remaining no-op rows still queued). Baseline path unified on .termed/ (ai_assurance said .term-ed/). No feature removed from the inventory lists; no file emptied.

Update 2027-01-01 (round 34 finish-incomplete): UE-391/412/413/414/432/433/434/452/465/472/474/485/492/493/512/513/532/533/548/552 A2A delegation spines live-wired via new shared-core `src/core/ai_live_a2a.rs` (roster/contracts, configured peers, contract-deadline/depth/subdelegation/budget + stall settings consumed, persisted .termed/a2a-*.jsonl outcome/canary/checkpoint/amendment/rollback/drill/heartbeat/escrow/task-event ledgers + contract baseline establishment), moved incomplete -> completed. Counts now completed 451 / incomplete 249 / not-started 351.
Purge 2027-01-01 (round 34): removed all fake-static A2A panel inputs — hardcoded bids (0.7/50c/5000ms/0.6), zero trust records, placeholder checkpoint, flat 5000 ms DAG estimates for every agent, sample amendment terms, zero-count attestation probes, and 13 `&[]` zero-state panels. No feature removed from inventory lists; no file emptied. Zero-caller scan of A2A-adjacent engines found only incomplete-feature engines (recommended_action, trace_diff, redact_summary, schema_snapshot_decode, parse_build_warnings) — kept for wiring, not deleted.
