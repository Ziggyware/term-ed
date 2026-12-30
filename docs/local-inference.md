# Local ONNX inference (default)

termed's built-in agent runs on **local ONNX inference by default**: a chat
model and a document-embedding encoder execute on your machine through
ONNX Runtime. No API key, and no network after the first model download.
Prompts and project content stay on the machine.

The only alternative built-in provider is `custom` — your own
OpenAI-compatible server (llama.cpp, Ollama, vLLM, a hosted API), selected
explicitly by naming its API base URL. If a custom provider fails mid-turn
(401/403/5xx/unreachable), the turn finishes on the local model instead of
ending with an error. External ACP agents are unchanged (Backend setting).

Settings from older versions migrate automatically: any stored provider
that no longer exists becomes `local`, its endpoint/key-variable are
cleared, and remote lane model ids are dropped. A saved key file from an
older version is never read; remove it from **Settings → AI agent
configuration → Remove Saved API Key**.

## Requirements

You do not run the Python server yourself. termed materializes its embedded
server under `~/.config/termed/`, starts it on first chat or embedding use,
reuses a healthy already-running server, restarts a stale/failed/config-
mismatched one, and shifts to a nearby free loopback port if another app owns
the configured port. The same embedded server provides chat completions,
`/v1/embeddings`, and optional reranking.

The only prerequisite is Python 3.10+ (on `PATH`, or named by
`agent.python_command` / `TERMED_PYTHON`). termed probes `python3`/`python`
(on Windows also the `py` launcher, first) plus any interpreter you named, and
skips names that do not actually run Python — notably the Microsoft Store
alias stub that bare `python` resolves to on Windows when no real install
exists. If a probed interpreter already has
`onnxruntime`, `tokenizers`, and `numpy`, termed uses it directly. If none
does, termed automatically creates a managed virtual environment at
`~/.config/termed/python-env/` and pip-installs the embedded requirements
there on first use — no manual `pip install` and no manually started server.
Set `TERMED_NO_MANAGED_PYTHON=1` to disable that fallback (termed then uses
only the interpreter you selected). First-run progress appears in the agent
panel; package/server output is appended to `~/.config/termed/onnx-server.log`.

- GPU acceleration uses the execution provider your ONNX Runtime build
  ships: `onnxruntime-gpu` for CUDA, `onnxruntime-directml` for DirectML
  on Windows, the standard wheel for CoreML on macOS. To use a GPU build,
  point `agent.python_command` (or `TERMED_PYTHON`) at an environment that
  has it installed; otherwise the managed environment installs the standard
  CPU wheel. The CPU provider is always available as the fallback.

## Models

| Role | Default | Size |
|---|---|---|
| Chat | `onnx-community/Qwen2.5-Coder-0.5B-Instruct` | ~640 MB (int8, CPU) / ~555 MB (q4f16, GPU) |
| Embeddings | `Xenova/bge-small-en-v1.5` | ~34 MB (quantized) |

Both download from Hugging Face on first use into
`~/.config/termed/onnx-models/`; after that, inference is fully offline.
Only the weight variant your precision policy selects is fetched. Set
**Model** to another ONNX repo id or a local directory containing
`model.onnx` and `tokenizer.json`; set the embedding model in
**Settings → Backends → Embeddings** or `--local-embedding-model`.
`HF_ENDPOINT` overrides the Hub base URL (mirrors, corporate networks).
Fetching ahead of time with `termed --local-prefetch` is optional; first use
downloads automatically.

The two roles are not interchangeable: an embedding-only model
(BGE, E5, MiniLM, Nomic/Mxbai/Snowflake embed, GTE, Granite
Embedding, EmbeddingGemma, …) set as the chat **Model** can never
generate a first token, and a chat/instruct model set as the
embedding model cannot encode. termed detects known families and
fails fast with the fix instead of hanging — in Settings when you
save, and again when the local server starts. Unknown model ids are
never blocked, and custom-provider model names are not checked.

Small on-device models emit `<tool_call>` text rather than schema tool
calls; termed parses that (plus the other shapes providers produce), and
the tool set is trimmed while local inference is active.

## Runtime configuration (`agent.onnx`)

Start with the **runtime mode** (`agent.onnx.preset`, first row of the
ONNX group in Settings → AI agent configuration, palette command
*Agent: ONNX Runtime Mode (Preset)*, or `--onnx-preset` /
`TERMED_ONNX_PRESET`): one high-level choice that writes the whole
knob mapping. The individual knobs stay editable under
**ONNX Advanced**; editing any of them by hand flips the mode to
`custom`. A preset never enables the admin memory-hack opt-in, and
preserves device index, thread affinity, profiling path, draft/rerank
models and embedding pooling/prefixes. Settings files from before
presets load with their exact knob values, labelled `custom` unless
they already match a mode.

| Mode | Intent | Key knob values (rest = balanced defaults) |
|---|---|---|
| `balanced` (default) | Research-grade defaults | Auto EP chain, precision auto, graph `all`, caches/spinning/warmup/prefix cache on, context 8192 |
| `max-performance` | Everything on | Context 16384, prefill chunk 1024, prefix cache 32 entries/1024 MiB, speculative 8, embedding batch 16384, safe memory hacks on |
| `low-latency` | Fastest first token | Spin window 2000 µs, prefill chunk 128, prefix cache 16/512 MiB, speculative 6, inter-op 1 |
| `low-memory` | Small footprint | Precision int8, prefix cache/arena/memory-pattern/prepacking/caches off, context 4096, embedding batch 1024 |
| `battery-saver` | Quiet and cool | Spinning/warmup off, 2 intra threads, graph `extended`, context 4096, prefix cache 4/64 MiB, timer default |
| `deterministic` | Reproducible output | Deterministic compute, temperature 0, top-p 1, top-k/min-p off, penalties neutral, seed 42, speculative off |
| `cpu-only` | Never touch GPU/NPU | Providers `[cpu]`, precision int8 |
| `gpu` | Prefer the GPU | Providers `[cuda, directml, coreml, cpu]`, precision q4f16, prefix cache 16/512 MiB |
| `custom` | Hand-set knobs | Whatever the advanced knobs currently say; selecting it changes nothing |

Every knob below is editable in **Settings → AI agent configuration** —
all of them, including every `agent.onnx.memory` and `agent.retrieval`
field — or in settings JSON. Changing the mode or any knob restarts
the local server with the new configuration on the next prompt — the
server reports a config hash in `/healthz` and termed compares it.

| Setting | Default | Meaning |
|---|---|---|
| `preset` | `"balanced"` | Runtime mode (table above); `custom` = hand-set knobs. |
| `execution_providers` | `[]` (auto) | Preference order, e.g. `["directml", "cpu"]`. Auto chain: CUDA → DirectML → CoreML → MIGraphX → ROCm → OpenVINO → QNN → XNNPACK → CPU, filtered to what the installed runtime has, with per-provider options and fallback when a provider fails to create a session. CPU is always appended. |
| `device_id` | `null` | GPU device index for CUDA/DirectML/ROCm. |
| `intra_threads` | `0` | Intra-op threads; 0 = physical core count (SMT siblings mostly burn power in single-token decode). |
| `inter_threads` | `0` | Inter-op threads; >0 switches to parallel execution mode. |
| `graph_optimization` | `"all"` | `all` / `extended` / `basic` / `disabled`. |
| `precision` | `"auto"` | Weight variant: auto = q4f16 on GPU providers, int8 on CPU. Or force `q4`, `q4f16`, `int8`, `q8`, `fp16`, `fp32`. Only the chosen variant downloads; the same policy picks among variants already on disk. |
| `optimized_cache` | `true` | Cache the optimized graph on disk (keyed by model, providers, precision) so later loads skip graph optimization. |
| `ep_context_cache` | `true` | Cache compiled EP context (DirectML/OpenVINO/QNN/CoreML) next to the optimized graph. |
| `allow_spinning` | `true` | Thread-pool spinning for lower decode latency; disable to save power. |
| `spin_duration_us` | `0` | Spin duration cap in microseconds (0 = runtime default). |
| `thread_affinity` | `""` | Intra-op thread affinity string passed to the runtime. |
| `memory_pattern` | `true` | Memory-pattern planning for repeated shapes. |
| `cpu_arena` | `true` | CPU memory arena allocator. |
| `denormal_as_zero` | `true` | Flush denormals to zero (avoids pathological slowdowns). |
| `prepacking` | `true` | Weight prepacking for quantized matmuls. |
| `deterministic` | `false` | Deterministic compute where the runtime supports it. |
| `profiling` | `""` | Profiling output path prefix; empty = off. |
| `warmup` | `true` | Tiny warmup inference after load so lazy allocation does not land on the first token. |
| `context_length` | `8192` | Prompt+output budget; longer prompts keep the head (system prompt) and recent tail. 0 = model maximum. |
| `chunked_prefill_tokens` | `512` | Prefill chunk size; non-final chunks skip the LM head entirely. 0 = single-shot. |
| `prefix_cache` | `true` | Reuse KV cache across turns by longest common prompt prefix (sliced to the shared length). |
| `prefix_cache_entries` | `8` | Cached prefixes kept (LRU). |
| `prefix_cache_mb` | `256` | Prefix-cache byte cap. |
| `temperature` / `top_p` / `top_k` / `min_p` | `0.2` / `0.9` / `40` / `0.05` | Local sampling. Min-p floors relative to the top token; temperature 0 is greedy. |
| `repetition_penalty` | `1.1` | Over the last 64 generated tokens. |
| `frequency_penalty` / `presence_penalty` | `0.0` | OpenAI-style penalties over generated tokens. |
| `seed` | `null` | Fixed sampling seed for reproducible replies. |
| `draft_model` | `""` | Optional small draft model (repo id or directory) for speculative decoding with exact rejection sampling — output distribution is unchanged, decode is faster when the draft guesses well. Same tokenizer family required. |
| `speculative_tokens` | `4` | Draft tokens proposed per verification round. |
| `embedding_pooling` | `"auto"` | `auto` uses the per-family preset (BGE/MXBai/Snowflake/GTE = CLS, E5/Nomic/MiniLM = mean); or force `mean` / `cls` / `last`. |
| `embedding_query_prefix` / `embedding_passage_prefix` | `null` | Override the preset instruction prefixes (BGE query instruction, E5 `query:`/`passage:`, Nomic `search_query:`/`search_document:`). A single space forces none. |
| `embedding_dimensions` | `0` | Matryoshka truncation to N dimensions (renormalized); 0 = full. |
| `embedding_batch_tokens` | `8192` | Token budget per embedding batch (length-sorted to minimize padding). |
| `embedding_max_length` | `512` | Encoder truncation length. |
| `rerank_model` | `""` | Optional cross-encoder repo/directory; when set, retrieval hits are reranked via `/v1/rerank`. |

## Memory hacks (`agent.onnx.memory`)

The local server (version 2.1.3) can apply ten operating-system memory
and scheduling optimizations ("hacks") around the model: locking weights
in RAM, large pages, zero-copy mapping, shared-memory IPC, core pinning,
priority, NUMA placement, GPU pinned staging, prefetch, and working-set
protection for the index and prefix cache.

Two rules govern all ten:

- **Safe hacks are on by default.** Anything that needs administrator
  rights or a special OS privilege is **admin-gated**: it is only
  attempted when `admin_opt_in` is `true`. With the opt-in off, gated
  hacks never make a privileged call; their status reads
  `skipped: admin opt-in off`.
- **Everything is best-effort.** A hack that cannot apply — privilege
  not held, no large pages free, single NUMA node, no CUDA runtime —
  degrades to normal behavior with a status detail explaining why. No
  hack failure crashes the server or blocks inference.

| # | Hack | What it does | Admin needed | Status key |
|---|---|---|---|---|
| 1 | Lock weights + KV in RAM | Pins weight and KV-cache pages so they are never paged out (`VirtualLock` + working-set sizing on Windows, `mlock` on POSIX), capped by `max_locked_mb`. Large locks are admin-gated. | For large locks | `lock_weights` |
| 2 | Large-page arena | Allocates the weight/cache arena from large pages (`MEM_LARGE_PAGES` on Windows, `MAP_HUGETLB` on Linux) to cut TLB misses; falls back to normal pages when large pages are unavailable or fragmented. | Yes | `large_pages` |
| 3 | mmap weights, zero-copy | Maps single-file model weights directly from disk instead of copying them into RAM; the OS page cache is shared with anything else mapping the file. Models with external-data sidecars are path-loaded, and the sidecar bytes are mapped, prefetched, and locked where possible. | No | `mmap_weights` |
| 4 | Shared-memory IPC | Embeddings and rerank requests travel through a file-backed shared-memory segment instead of HTTP, removing socket and serialization overhead from retrieval. Chat streaming stays on HTTP. HTTP is the automatic fallback if the segment cannot be created. | No | `shared_memory_ipc` |
| 5 | P-core pinning | Pins inference threads to performance cores via CPU sets, using each core's efficiency class and excluding SMT siblings, so decode does not land on efficiency cores. | No | `p_core_pinning` |
| 6 | Priority boost | Raises the server to `HIGH` priority class — never realtime — opts out of EcoQoS / power throttling, and requests finer timer resolution (`timeBeginPeriod`, `timer_resolution_ms`). On POSIX, `nice` is only touched with admin opt-in. | POSIX `nice` only | `priority_boost` |
| 7 | NUMA-aware placement | Places the arena and thread affinity on the NUMA node closest to the work. On a single-node machine this reports not applicable. | No | `numa_aware` |
| 8 | GPU pinned staging | Stages host-to-device transfers through pinned host memory (`cudaHostAlloc`) when the CUDA runtime is present. DirectML has no pinned-host-memory equivalent; there it is residency management only, not pinning. | No | `gpu_pinned_memory` |
| 9 | Prefetch / standby warming | Asks the OS to page weights in ahead of use (`PrefetchVirtualMemory` on Windows, `madvise(MADV_WILLNEED)` on POSIX) so first-token latency does not pay page-in costs. | No | `prefetch` |
| 10 | Index + prefix-cache protection | Protects the workspace index and prefix cache in the working set, and persists the prefix cache to disk with dirty-page tracking (write-watch / hash-diff) so unchanged pages are not rewritten. The persisted cache is keyed by model + config hash; a corrupt cache file is ignored, never fatal. | No | `protect_index_and_cache` |

### Configuration

Defaults — every hack requested, admin opt-in off, so gated hacks report
`skipped: admin opt-in off` until you opt in:

```json
{
  "agent": {
    "onnx": {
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
    }
  }
}
```

`max_locked_mb` caps hack 1 (and the locked portion of hack 10); `0`
means an automatic cap set as a fraction of installed RAM (see Risks).
`timer_resolution_ms` is the timer period requested with hack 6.

Ways to enable the admin-gated hacks:

- **Settings UI:** **Settings → AI agent configuration** has a toggle or
  editor for every memory-hack field (admin opt-in, lock weights, large
  pages, mmap, shared-memory IPC, P-core pinning, priority boost, timer
  resolution, NUMA, GPU pinned memory, prefetch, index/cache protection
  and the locked-memory cap).
- **Settings JSON:** set `"admin_opt_in": true` in the block above.
- **CLI / environment:** `termed --onnx-admin-hacks` (or
  `TERMED_ONNX_ADMIN_HACKS=1`) sets `admin_opt_in` for the launch.

Like every `agent.onnx` knob, changing these restarts the local server
with the new configuration on the next prompt.

### Status: `/healthz`

`GET /healthz` gains a `memory_hacks` object: the `admin_opt_in` state,
`locked_bytes` (bytes currently locked in RAM), and one entry per hack
with `requested` (config asked for it), `effective` (it actually
applied), and `detail` (why not, when it did not — for example
`skipped: admin opt-in off`). It also reports `shm_segment`, the path of
the shared-memory segment when hack 4 is effective, or `null` when IPC
is off or fell back to HTTP.

### One-time Windows grant (lock pages / large pages)

Hacks 1 (large locks) and 2 need the **Lock pages in memory** privilege.
Grant it to your user account once:

1. Press `Win+R`, run `secpol.msc` (Local Security Policy; approve the
   elevation prompt if one appears).
2. Go to **Local Policies → User Rights Assignment**.
3. Open **Lock pages in memory**.
4. Click **Add User or Group…**, add your Windows user account, and
   confirm with **OK**.
5. **Sign out and back in** (or restart) so your session picks up the
   new privilege.

Large pages need this same privilege — there is no separate grant.
After the grant, running termed elevated is **not required**, and it is
not recommended as a substitute: elevation gives the whole editor admin
rights to satisfy one memory call, while the grant gives your account
exactly the one privilege the hacks check for. On Linux, large pages
additionally need reserved huge pages (`vm.nr_hugepages`); with none
reserved, hack 2 falls back to normal pages and says so in its detail.

### Risks and caps

- **Locked memory is unreclaimable.** Pages locked by hack 1 cannot be
  paged out under memory pressure; the OS pages out other applications
  instead, and enough locked memory can starve the editor, browser, or
  build running next to termed. That is why `max_locked_mb: 0` caps
  locking at a fraction of installed RAM rather than the whole model:
  the cap leaves headroom for the OS and everything else. Do not lock a
  huge model on a small-RAM machine — lower `max_locked_mb`, or set
  `lock_weights: false`, when the model is a large share of your RAM.
- **Priority ceiling is `HIGH`, never realtime.** Realtime priority can
  starve input, audio, and OS threads and make the machine appear hung;
  `HIGH` plus the EcoQoS opt-out gets the scheduling win without that
  risk.
- **Shared-memory segment privacy.** The segment is a file-backed
  mapping in your user-private cache directory with a random name, so
  other users cannot read it under normal filesystem permissions. Its
  contents are embedding/rerank payloads derived from your project —
  treat it with the same care as the workspace index. If that is not
  acceptable, set `shared_memory_ipc: false`; retrieval falls back to
  HTTP with no other change.

### Honest limits

- **ONNX Runtime's internal allocations are not in the arena.** The
  large-page arena holds the weight bytes and cache buffers termed
  allocates itself; buffers the runtime allocates internally (activations,
  provider workspaces) use ordinary pages and are not locked or
  large-paged by these hacks.
- **DirectML pinning is unavailable.** Hack 8 is real pinned staging
  only on CUDA (`cudaHostAlloc` when the CUDA runtime is present). On
  DirectML it manages residency only — the status detail says so rather
  than claiming pinning.
- **Zero-copy has edges.** Hack 3 is fully zero-copy for single-file
  models. External-data sidecars are mapped, prefetched, and locked, but
  the runtime may still copy some tensors during session creation.
- **Windows paths are unverified in the Linux sandbox.** The Windows
  implementations call Win32 through ctypes/FFI and were not exercised
  on a real Windows machine during development. Verify on your machine
  before trusting them:

  1. Enable the opt-in (toggle, JSON, or `--onnx-admin-hacks`) and, on
     Windows, complete the one-time grant above and sign back in.
  2. Send a prompt so the server restarts with the new configuration.
  3. `curl http://127.0.0.1:8080/healthz` (adjust the port if you
     changed the local endpoint) and read `memory_hacks`: each hack's
     `effective` flag and `detail`, `locked_bytes` greater than zero
     when locking applied, and `shm_segment` set when IPC is live.
  4. A `detail` of `skipped: admin opt-in off` means the opt-in did not
     reach the server; a privilege error after opting in usually means
     the grant was made but the session has not been refreshed by
     signing out and back in.

## Port conflicts

The default endpoint is `http://127.0.0.1:8080/v1`. If another app
already owns that loopback port — it answers, but not with termed's
`/healthz` shape and not as an OpenAI-compatible server — termed starts
its ONNX server on the next free port (8081–8090), shows a notice
("Port 8080 is used by another app; local ONNX server started on 808N
instead"), and uses the shifted endpoint for chat, embeddings and
retrieval for the rest of the session. Settings are not rewritten. A
foreign OpenAI-compatible server (llama.cpp, Ollama, …) at the
configured endpoint is used as-is instead. To pin a different port
permanently, set `agent.local_endpoint` in Settings.

Auto-context retrieval at the start of an agent turn is bounded to
10 seconds total with per-phase status (scanning / indexing /
retrieving); past the budget the turn proceeds with keyword snippets
instead of waiting on a cold embedding server. With a custom chat
provider, termed still warms the embedded embeddings server in the
background at agent-session start and on each turn, so later prompts get
hybrid retrieval without any manually started Python process. With the
local chat provider, the first step ensures the same server with visible
progress before inference.

## Document embeddings and retrieval (`agent.retrieval`)

The encoder loads alongside the chat model — embeddings are a default
path, not an opt-in. Retrieval is hybrid, because pure vector search
misses exact identifiers and pure lexical search misses paraphrases:

- dense BGE vectors (CLS pooling, query instruction, L2-normalized);
- BM25 over identifier-aware tokens (camelCase/snake_case split);
- reciprocal-rank fusion of the two rankings;
- MMR diversification with a per-file cap;
- optional cross-encoder reranking (`rerank_model`).

The workspace index persists under `~/.config/termed/index/` with
content-hash invalidation and int8-quantized vectors: unchanged chunks
are never re-embedded. It powers **Find Related Code** (`Ctrl+Alt+F`) and
automatic retrieved context in agent prompts.

| Setting | Default | Meaning |
|---|---|---|
| `hybrid` | `true` | Fuse BM25 with dense vectors; off = dense only. |
| `mmr_lambda` | `0.7` | Relevance vs diversity tradeoff. |
| `persist_index` | `true` | Keep the per-workspace index on disk. |
| `chunk_bytes` | `1200` | Target chunk size. |
| `chunk_overlap_lines` | `2` | Overlap between consecutive chunks. |
| `min_score` | `0.25` | Minimum dense cosine for a hit (lexically exact hits still surface when hybrid). |
| `max_hits_per_file` | `4` | Per-file cap in results. |
| `agent_context` | `true` | Inject retrieved chunks into agent prompts. |
| `agent_context_bytes` | `12288` | Byte budget for retrieved context. |

## CLI

```sh
termed --local                                # affirm the default for this launch
termed --local-serve                          # advanced: foreground server (normal use never needs this)
termed --local-serve --local-model <repo|dir> --local-port 9090
termed --local-prefetch                       # optional: download chat + embedding models ahead of time
termed --local-embedding-model <repo|dir>     # encoder override (env TERMED_EMBEDDING_MODEL)
termed --onnx-providers directml,cpu          # env TERMED_ONNX_PROVIDERS
termed --onnx-precision q4                    # env TERMED_ONNX_PRECISION
termed --onnx-threads 8                       # env TERMED_ONNX_THREADS
termed --onnx-admin-hacks                     # env TERMED_ONNX_ADMIN_HACKS; sets memory.admin_opt_in
termed --local-endpoint http://127.0.0.1:9090/v1
```

`GET /healthz` on the server (version 2.1.3) reports status, models, the
config hash, and live runtime state: providers actually in use, weight
variant, threads, prefix-cache hits/tokens saved, tokens/second,
speculative acceptance, and the `memory_hacks` status plus `shm_segment`
path described above. The agent's `local_inference` tool (`status` / `download` /
`start`) surfaces the same information in-session.
