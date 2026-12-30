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

- Python 3.9+ with ONNX Runtime:

  ```sh
  pip install -r local_inference/requirements.txt
  ```

- GPU acceleration uses the execution provider your ONNX Runtime build
  ships: `onnxruntime-gpu` for CUDA, `onnxruntime-directml` for DirectML
  on Windows, the standard wheel for CoreML on macOS. The CPU provider is
  always available as the fallback.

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
Fetch everything ahead of time with `termed --local-prefetch`.

Small on-device models emit `<tool_call>` text rather than schema tool
calls; termed parses that (plus the other shapes providers produce), and
the tool set is trimmed while local inference is active.

## Runtime configuration (`agent.onnx`)

Every knob below is editable in **Settings → AI agent configuration** (the
common ones) or settings JSON (all of them). Changing any of them restarts
the local server with the new configuration on the next prompt — the
server reports a config hash in `/healthz` and termed compares it.

| Setting | Default | Meaning |
|---|---|---|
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
termed --local-serve                          # run the server in the foreground
termed --local-serve --local-model <repo|dir> --local-port 9090
termed --local-prefetch                       # download chat + embedding models
termed --local-embedding-model <repo|dir>     # encoder override (env TERMED_EMBEDDING_MODEL)
termed --onnx-providers directml,cpu          # env TERMED_ONNX_PROVIDERS
termed --onnx-precision q4                    # env TERMED_ONNX_PRECISION
termed --onnx-threads 8                       # env TERMED_ONNX_THREADS
termed --local-endpoint http://127.0.0.1:9090/v1
```

`GET /healthz` on the server reports status, models, the config hash, and
live runtime state: providers actually in use, weight variant, threads,
prefix-cache hits/tokens saved, tokens/second, and speculative
acceptance. The agent's `local_inference` tool (`status` / `download` /
`start`) surfaces the same information in-session.
