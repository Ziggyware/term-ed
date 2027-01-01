# Feature velocity — how rounds write 50 changes fast

Michael, 2027-01-01: "think of ways to increase speed at writing
features in termed". This is the system; the cron body carries the
protocol, this doc explains it.

## Bottlenecks found (evidence)

1. **Serial single-agent rounds.** 50 items by one agent is the
   ceiling; rounds 33–35 took ~1h for 20. Fix: parallel builder
   packets with disjoint file ownership (protocol in cron body).
2. **Release build 6m10s** (round 35), no `[profile]` tuning, GNU
   ld. Fix: `[profile.fast]` (release semantics, LTO off,
   codegen-units=256, incremental) for round verification +
   clang/lld linker scoped to `x86_64-unknown-linux-gnu` in
   `.cargo/config.toml` (Windows MSVC untouched). `--release`
   remains the shipped-quality build, unchanged. No sccache/mold
   on the VM; lld was already installed.
3. **Repetitive wiring.** Each `ai_live_*.rs` round re-wrote the
   same spine (`.termed/` paths, JSONL reads, atomic rotation,
   panel lines). Fix: `src/core/ai_live_harness.rs` — call it,
   don't rewrite it. Registry was already table-driven
   (`command_table!` in `src/commands.rs`, one row per command +
   exhaustive `desktop_effect` arm); no quadruple listing remains.
4. **Hand ledger bookkeeping.** Fix: `scripts/ledger.py`
   (`counts` / `validate` / `complete UE-… --round N --note …` /
   `warnings build.log`). Validator confirmed 471/229/351 exact.
5. **Context burn.** Fix: grep-first/section-read rules + compact
   round brief (selected 50 + file-ownership map) in cron body.
6. **107 warnings.** `scripts/ledger.py warnings <log>` counts
   them per round; recorded in ledger, ratchet toward zero
   (purge mandate).

## Scaffold

```
scripts/feature_scaffold.py ai_live_security --ue UE-421,UE-422 \
    --title "AI: Security Posture" --slug ai.security-posture
```

Emits the harness-based module, registers it in `mod.rs`, prints
the exact remaining wiring rows (command_table row,
desktop_effect arm, dispatch pattern, ledger command).

## Round flow (cron-enforced)

Coordinator selects 50 (finish-incomplete-first) → partitions into
5–8 packets by module/file with disjoint ownership → parallel
builder subagents, scaffold-first, grep-first → coordinator merges,
one integration pass → `scripts/ledger.py complete …` → push →
`cargo build --profile fast` (timed, warnings counted) → fix +
re-push on failure → report. `--release` build only when Michael
asks or a round ships a flagship he will run.
