# Testing: runthrough, agentic scenarios, performance budgets

## Screen runthrough (`tests/runthrough.rs`)

- `every_screen_renders_and_navigates`: editor, explorer, agent panel and
  every palette screen (commands, files, themes, languages, settings,
  agent settings, sub-agents, skills, plugins, Backends & Services,
  agent picker, go-to-line), find/replace/search, context menu, hover,
  signature help and problems — rendered at 80×24, 200×60, 40×10 and
  120×40, navigated row by row (Down/PgDn/PgUp/Up), resized mid-open,
  closed with Esc. Asserts no panic and no blank render.
- `config_screens_every_row_selectable_with_description`: every row of
  Settings / Agent settings / Backends has a non-empty label and
  description, and renders selected. (This caught empty back-row
  descriptions.)
- `seeded_key_fuzz_no_panic`: 6,000 deterministic pseudo-random keys
  (xorshift, fixed seed) with modifiers across screens, plus a 200 KB
  single-line paste; bounded time, no panic.
- Settings dropdowns/hints/number-stepping: `tests/management.rs`
  (`dropdowns_select_enums_and_persist`,
  `every_field_hint_mentions_default_and_enums_are_dropdowns`,
  `numeric_edit_steps_with_arrows_and_clamps`,
  `backends_rows_description_and_action_agree`, config-coverage test).
- IntelliSense: `tests/intellisense.rs` — fake LSP server over real
  stdio (initialize/completion+snippet+additionalTextEdits/hover/
  definition/rename/signature/code actions/formatting/diagnostics/
  crash/malformed+oversize rejection), Cargo.toml context/index-cache/
  diagnostics with fixtures (no network), settings rows, and an ignored
  live rust-analyzer probe
  (`cargo test --test intellisense live_rust_analyzer -- --ignored`).

## Agentic scenarios (existing suites)

`tests/agent.rs`, `tests/builtin_agent.rs`, `tests/agent_failover.rs`,
`tests/automation.rs`, `tests/supervised_agents.rs` cover plain replies,
tool calls (read/edit/write/search/run), malformed tool-call and
length-stop recovery, sub-agent delegation, approvals
(ask/deny/risk_assessed), read-only enforcement, retrieval, custom→local
failover, stall timeout and cancellation, each watchdog-bounded. The
only failure is the known pre-existing sandbox failure
`https_bearer_auth_redacts_errors_and_refuses_cross_origin_redirects`.

## Performance budgets (`perf_budgets`, debug build, this sandbox)

Generous ceilings; measured values printed with `--nocapture` on the
test binary directly.

| Metric | Budget | Measured |
|---|---|---|
| Startup + first frame (10k-line file) | < 10 s | ~0.7–1.2 s |
| Frame render avg (160×50, 10k lines) | < 100 ms | ~32 ms |
| Typing per key (10k lines) | < 50 ms | ~0.06 ms |
| Idle tick avg | < 20 ms | ~0.002 ms |
| 10k-diagnostics frame | < 2 s | ~0.28 s |
| 100× settings open/render/close | < 20 s | ~0.8 s |
| Minified workspace collect (20×500 KB lines) | < 30 s | ~13 ms |

Bugs found by the harness and fixed:

1. **Typing dragged to 137 ms/key** when no language server was
   installed: server resolution scanned `PATH` on every keystroke
   because a resolve miss was never cached. Misses are now remembered
   (60 s) and auto-completion is debounced (60 ms). Typing is now
   ~0.06 ms/key.
2. **Diagnostics flood**: editor rendering cloned/scanned all
   diagnostics/inlay/semantic tokens per frame; now filtered to the
   visible window first.
3. Empty descriptions on settings back rows.

Background work inventory: LSP reader threads (blocking reads, no
polling), debounced didChange (150 ms) and completion (60 ms) from the
UI tick, local-server health probes on demand (2 s timeout), agent
stall watchdog in the worker. Idle tick measured ~2 µs.
