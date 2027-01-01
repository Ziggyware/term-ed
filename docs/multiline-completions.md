# Advanced multi-line completions

Whole-block ghost-text predictions (function bodies, match arms, test
scaffolds, config stanzas) in both TUI and desktop, composed from
ranked sources and suppressed aggressively: **a wrong multi-line
block is worse than none**, so below the confidence floor nothing is
shown and the panel says why.

## Keys (all rebindable, `key_*` settings)

| Action | Default |
|---|---|
| Invoke now | `Alt+\` |
| Accept all | `Tab` (ghost visible; LSP popup wins while open) |
| Accept next line | `Alt+Enter` |
| Accept next block | `Ctrl+Alt+Enter` |
| Accept next word | `Alt+Right` |
| Next / previous candidate | `Alt+]` / `Alt+[` |
| Dismiss | `Esc` |

Partial acceptance keeps the remainder as ghost; full acceptance
re-predicts immediately. Accepted text is one undo step. Typing the
ghost's next character consumes it instead of killing it. Desktop
also shows accept-granularity buttons on the ghost card. Palette:
`Completions: Invoke…`, `Accept…`, `Cycle Preset…`, `Panel…`.

## Sources and fallback chain

1. **Deterministic, instant** — structure prediction (close open
   block, match/if/body scaffolds), repeated-pattern continuation,
   next-edit prediction (a recent rename/replacement applied
   analogously at the caret), LSP snippet expansion to multi-line.
2. **Local model** — Qwen2.5-Coder FIM (`<|fim_prefix|>` …
   `<|fim_suffix|>` … `<|fim_middle|>`) against the local ONNX
   server, streaming into the ghost as tokens arrive.
3. **AI provider** — same FIM prompt to the configured custom
   provider, when enabled.

Context is packed by information value under a per-tier token
budget: retrieved workspace signatures (index), recent-edit
trajectory, diagnostics to avoid, imports/scope, then prefix tail +
suffix head. Ranking multiplies source base × identifier grounding
(suggested names must exist in scope/index — hallucinated names kill
trust) × delimiter balance × style match × historical acceptance ×
source weight. Per-language stop rules (Rust, C#, TS/JS, Python,
Go, generic) end generation at block boundaries; suffix overlap is
stripped. Debounced auto-trigger, cancellation on edit, stale-result
discard by anchor+revision, context-hash cache with speculative
prefetch of the post-accept context.

## Presets and advanced configuration

Presets set the whole bundle: `off`, `conservative`, `balanced`
(default), `aggressive`, `local-only`, `ai-max`. Every knob is
individually editable in **Settings → Multi-line completions** (49
fields, grouped/searchable) or in `settings.json` under
`intellisense.multiline`. Editing knobs away from a preset relabels
it `custom` automatically. Preset application preserves keybindings,
ghost style, language overrides, model choice and telemetry toggles.

```json
{
  "intellisense": {
    "multiline": {
      "preset": "balanced",
      "enabled": true, "tui": true, "desktop": true,
      "auto_trigger": true, "trigger_delay_ms": 350,
      "trigger_chars": "{([:,.= ", "min_prefix_chars": 0,
      "source_local_model": true, "source_ai_provider": false,
      "source_lsp_snippets": true, "source_structure": true,
      "source_pattern": true,
      "weight_local_model": 100, "weight_ai_provider": 110,
      "weight_lsp_snippets": 80, "weight_structure": 70,
      "weight_pattern": 60,
      "max_lines": 12, "max_chars": 1200, "min_confidence": 35,
      "prefix_lines": 60, "suffix_lines": 30,
      "use_workspace_index": true, "use_diagnostics": true,
      "use_recent_edits": true,
      "temperature_milli": 200, "top_p_milli": 950, "max_tokens": 384,
      "model": "",
      "cache_entries": 128, "cache_ttl_secs": 300,
      "latency_budget_ms": 4000, "degrade_single_line": true,
      "ghost_opacity": 55, "ghost_italic": true, "ghost_color": "",
      "show_confidence": true, "telemetry": true,
      "key_invoke": "Alt+\\", "key_accept_all": "Tab",
      "key_accept_line": "Alt+Enter", "key_accept_block": "Ctrl+Alt+Enter",
      "key_accept_word": "Alt+Right", "key_next": "Alt+]",
      "key_prev": "Alt+[", "key_dismiss": "Esc",
      "language_overrides": { "markdown": "off", "rust": "max_lines=20" },
      "workspace_overrides": true
    }
  }
}
```

Per-language overrides: `"off"`, or comma-separated
`preset=…`, `max_lines=…`, `max_chars=…`, `min_confidence=…`,
`trigger_delay_ms=…`, `auto_trigger=true|false`. A workspace
`.termed/completions.json` (same shape as the `multiline` object)
overlays user settings when `workspace_overrides` is on. Old
settings files parse unchanged (all fields default).

## Viability: model tiers

The shipped local model (Qwen2.5-Coder-0.5B) is the viability floor:
context engineering carries it, but blocks improve materially with
size. The Completions panel names your tier and the upgrade:

| Tier | Model | Approx. size | Context budget |
|---|---|---|---|
| tiny | Qwen2.5-Coder-0.5B ONNX (default) | ~0.5 GB | 1k tokens |
| small | Qwen2.5-Coder-1.5B / 3B ONNX | ~1–2 GB | 2k tokens |
| large | 7B+ coder via custom endpoint | 4 GB+ | 4k tokens |
| provider | configured AI provider | — | 8k tokens |

Set `intellisense.multiline.model` (or the agent model) to a bigger
coder model, or enable `source_ai_provider` with a custom provider,
to raise viability. When nothing shows, the panel/status says why
(model unavailable, suppressed below confidence, source off) and
what would improve it.

## Telemetry and offline eval

Status bar shows source, confidence, candidate n/m and latency
while a ghost is up. `Completions: Panel` shows real counted
shown/accepted per source, acceptance rate, median latency,
identifier-grounding rate, cache hits/misses and suppression count.

Offline eval (no cargo): `python3 tools/completion-eval.py` replays
held-out lines from this repo and scores exact/overlap/grounding/
latency per preset and source; add `--endpoint … --model …` to score
a model. Measured 2027-01-01 on this VM (40 samples, hide 6, seed 7,
Rust): structure shown 100%, mean line overlap 0.14, grounding
100%, median 0.1 ms; pattern shown 5%, grounding 100%; model rows
unavailable (no local ONNX server on the VM) — model numbers must
be measured where the model runs. Deterministic candidates are
therefore treated as scaffolding, and the confidence floor plus
grounding gate keep model output honest.
