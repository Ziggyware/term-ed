# Agent Configuration Reference

## Primary Agent Configuration

| Setting | Meaning |
|---|---|
| Backend | `builtin` (default), `custom`, or exact ACP agent name; legacy `auto` selects built-in |
| Custom ACP command | argv string with quoted args; no shell expansion |
| Model | Provider model ID; empty = provider default or first discovered |
| API base URL | Custom provider only: OpenAI-compatible base URL; naming one selects `custom`, clearing it falls back to `local` |
| Local ONNX endpoint | Local server base URL for `local` provider; default `http://127.0.0.1:8080/v1` |
| API key environment variable | Name of env var holding the key |
| Instructions | Role, conventions, additional instructions (use JSON for multi-line) |
| Step budget | 1–100 model/tool rounds per turn (default 30) |
| Read-only | Agent cannot edit/write files, run commands, or execute plugins |
| Command permissions | `ask` (default), `deny`, `risk_assessed`, `allow` — destructive commands always blocked |
| AI plugin tools | Expose plugin discovery/execution to the agent |
| Plugin allowlist | Comma-separated enabled plugin names; empty = all enabled except explicit denials |
| Attached skills | Comma-separated enabled skill IDs to include on each prompt |
| Sub-agent delegation | Whether the primary AI can delegate to specialists |
| Delegations per turn | 1–32 total tasks for whole root tree (default 4); descendants share budget |
| Task timeout | 10–1800 seconds (default 300) for root turn and inherited deadlines |
| Attach editor context | Include active file and selection in prompts and worker briefs |
| Built-in provider | `local` (default, on-device ONNX, no key/network) or `custom` (your own API base URL); `onnx` normalizes to `local`, `auto` inherits (sub-agents) |
| Maximum agent depth | 1–3 (default 2): root=0, child=1, grandchild=2; ancestors may lower the cap |
| Concurrent tasks | 1–8 active tasks (default 4), including waiting coordinators |
| Overwatch stall timeout | 15–600 seconds (default 150); child/approval/plugin waits exempt from idle detection |
| Pure generated functions | Enable bounded task-scoped data transforms; no code execution |
| Extended AI toolkit | Expose 100 host tools in 10 groups; write tools hidden from read-only agents |
| Toolkit groups | Comma-separated: `workspace`, `text`, `buffers`, `edit`, `filesystem`, `search`, `git`, `ui`, `code`, `session`; empty = all |
| Model output token budget | 256–16384 (default 4096), inherited restrictively |
| ONNX execution providers | Preference order (cuda, directml, coreml, rocm, openvino, qnn, xnnpack, cpu); empty = auto chain with fallback |
| ONNX precision / variant | `auto` (GPU q4f16, CPU int8), `q4`, `q4f16`, `int8`, `q8`, `fp16`, `fp32` |
| ONNX intra-op threads | 0 = physical core count |
| ONNX context length | Prompt+output budget; 0 = model maximum |
| ONNX prefix KV cache | Reuse KV cache for shared prompt prefixes across turns |
| Local temperature / top-p / top-k / min-p | Local sampling controls |
| ONNX draft model | Optional draft model for speculative decoding |
| ONNX admin memory hacks | Opt-in for admin-gated memory hacks (large locks, large pages); off = never attempted, status `skipped: admin opt-in off` |
| ONNX shared-memory IPC | Embeddings/rerank over a shared-memory segment instead of HTTP; HTTP fallback, chat streaming stays HTTP |
| Embedding pooling | `auto` (per-family preset), `mean`, `cls`, `last` |
| Hybrid retrieval | Fuse BM25 lexical ranking with dense vectors |
| Retrieved context in prompts | Inject hybrid-retrieved workspace chunks automatically |

Full runtime reference: [local-inference.md](local-inference.md).

## Everything is configurable in the app

Enum-like settings (provider, backend, command policy, ONNX precision /
graph optimization / embedding pooling, execution providers and toolkit
groups as checklists, theme, image protocol, Rust check command,
tri-state editor options) open a **dropdown** — arrows + Enter, Esc to
go back, type to filter; the current value is marked and each option
explains itself. Every other row's description states what it does, its
**default**, and for numbers the valid range (↑↓ steps the value in the
edit popup, clamped to the range). Lists show an example; optional
values say what empty means.

Every persisted configuration value is viewable and editable inside
termed — no settings-JSON, CLI or environment edit is required:

- **Settings** (top level): color theme, minimap, whitespace, indent
  guides, line numbers, word wrap, touch toolbar, Nerd Font icons,
  mobile layout, truecolor, image DPI scale, image protocol, cell-pixel
  override, search result limit, search binary skipping, disabled
  skills, the unattended-fix policy (enabled, apply-high-confidence,
  max file bytes, max proposals) and the AG-UI server port.
- **Settings → AI agent configuration**: every `agent.*` leaf, including
  the full `agent.onnx` runtime/sampling/embedding surface, every
  `agent.onnx.memory` hack, every `agent.retrieval` field, the plugin
  allow/deny lists, shell and Python commands, the Jev endpoint and the
  auto-allow/block risk thresholds. The same rows edit each sub-agent
  profile under **Settings → Sub-agents** (backend and custom command
  stay primary-only).
- Lists are comma-separated; empty clears an optional value back to its
  default (device ID, seed, AG-UI port). A single space in an embedding
  prefix forces no prefix. Invalid values are rejected by validation
  with the previous value kept.

A coverage test (`every_config_leaf_has_a_management_ui_field`) walks the
serialized settings tree and fails if any leaf lacks a UI row, so new
configuration fields cannot silently ship without one. The only
exceptions, by design:

- `version` — the settings schema version, written by migration.
- `agent.inherited_instructions` — runtime-only ancestor rules derived
  during delegation; never persisted, and editing them would let a
  worker widen beyond its parent.
- `sub_agents[].id` — the profile identity chosen at creation; the
  display name is editable instead.
- Secrets are never stored in settings: the API key is referenced by
  environment-variable *name* (`api_key_env`), and the Jev key is
  environment-only (`TERMED_JEV_API_KEY`).

CLI flags and `TERMED_*` environment variables remain as startup
overrides (for example `--dpi`/`TERMED_DPI`, `TERMED_IMAGE_PROTOCOL`,
`TERMED_CELL_PIXELS`, `--nerd-font`, `--mobile`, `--agui-port`,
`TERMED_SHELL`, `TERMED_PYTHON`, `TERMED_JEV_URL`,
`TERMED_AUTO_ALLOW=0`, and the `--onnx-*` flags); each one overrides the
persisted value it names, and the persisted value is what the settings
UI edits. Process-mode flags (`--local-serve`, `--local-prefetch`,
`--local-model`, `--local-port`, `--list-themes`, `--list-languages`)
select what a single invocation does rather than configuring the app,
so they stay CLI-only; the in-app equivalents are the local endpoint,
model and embedding-model settings.

## Minimal Example

```json
{
  "version": 5,
  "editor": { "minimap": false, "word_wrap": true },
  "agent": {
    "backend": "builtin",
    "provider": "local",
    "instructions": "Prefer small changes. Explain how to verify each change.",
    "sub_agents": true,
    "max_delegations": 3,
    "toolkit": true,
    "toolkit_groups": ["workspace", "text", "buffers", "search", "git"],
    "onnx": {
      "execution_providers": ["directml", "cpu"],
      "precision": "auto",
      "temperature": 0.2,
      "memory": {
        "admin_opt_in": false,
        "lock_weights": true,
        "large_pages": true,
        "mmap_weights": true,
        "shared_memory_ipc": true,
        "p_core_pinning": true,
        "priority_boost": true,
        "timer_resolution_ms": 1,
        "numa_aware": true,
        "gpu_pinned_memory": true,
        "prefetch": true,
        "protect_index_and_cache": true,
        "max_locked_mb": 0
      }
    },
    "retrieval": { "hybrid": true, "agent_context": true }
  }
}
```

## ONNX Memory Hacks (`agent.onnx.memory`)

Ten best-effort OS memory/scheduling optimizations for the local server.
Safe hacks default on; admin-gated hacks are only attempted when
`admin_opt_in` is `true` and otherwise report
`skipped: admin opt-in off`. Per-hack `requested`/`effective`/`detail`
status, `locked_bytes`, and the `shm_segment` path are reported in
`/healthz` under `memory_hacks`. Full description, the one-time Windows
"Lock pages in memory" grant, risks, and limits:
[local-inference.md](local-inference.md#memory-hacks-agentonnxmemory).

| Setting | Meaning |
|---|---|
| `admin_opt_in` | Default `false`. Allow admin-gated hacks (large locks, large pages, POSIX `nice`) to attempt privileged calls; also set by `--onnx-admin-hacks` / `TERMED_ONNX_ADMIN_HACKS` and the Settings toggle |
| `lock_weights` | Default `true`. Lock weight + KV pages in RAM (`VirtualLock`/`mlock`); large locks admin-gated, capped by `max_locked_mb` |
| `large_pages` | Default `true`. Large-page arena for weight bytes + cache buffers (`MEM_LARGE_PAGES`/`MAP_HUGETLB`); admin-gated, falls back to normal pages; runtime-internal allocations are not in the arena |
| `mmap_weights` | Default `true`. Zero-copy mmap of single-file model weights; external-data sidecars path-loaded and mapped/prefetched/locked |
| `shared_memory_ipc` | Default `true`. Embeddings/rerank over a file-backed shared-memory segment (user-private cache dir, random name); HTTP fallback, chat streaming stays HTTP; also a Settings toggle |
| `p_core_pinning` | Default `true`. Pin inference threads to performance cores via CPU sets (efficiency class, SMT siblings excluded); no admin needed |
| `priority_boost` | Default `true`. `HIGH` priority ceiling (never realtime), EcoQoS/power-throttling opt-out; POSIX `nice` only with admin opt-in |
| `timer_resolution_ms` | Default `1`. Timer resolution requested with `priority_boost` (`timeBeginPeriod` on Windows) |
| `numa_aware` | Default `true`. NUMA-aware arena placement and affinity; single-node machines report not applicable |
| `gpu_pinned_memory` | Default `true`. Pinned host staging for GPU transfers (`cudaHostAlloc` when the CUDA runtime is present); DirectML is residency only, not pinned |
| `prefetch` | Default `true`. Prefetch/standby warming of weight pages (`PrefetchVirtualMemory` / `madvise(MADV_WILLNEED)`) |
| `protect_index_and_cache` | Default `true`. Working-set protection for the index + prefix cache; prefix cache persists to disk with dirty-page tracking, keyed by model + config hash, corrupt cache ignored |
| `max_locked_mb` | Default `0` = automatic cap as a fraction of installed RAM; otherwise the megabyte cap on locked memory |
