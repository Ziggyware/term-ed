# Multi-AI maximal throughput

Michael, 2027-01-01 14:56 CST: "use other ai systems to make changes so
that maximal thruput is achieved."

Tool: `tools/multi-ai/dispatch.py` (stdlib only). Composes with the
SPEED PROTOCOL (docs/feature-velocity.md): external-AI packets are just
more parallel builders under disjoint file ownership + coordinator
merge. Muse subagents remain the backbone that edits the repo; external
lanes multiply drafting throughput. **External output is untrusted** —
nothing lands without the deterministic verification gate (gate checks
in dispatch.py, then coordinator integration, push, fast build).

## Lanes probed 2027-01-01 (real code tasks, measured)

| Lane | Route | Result |
|---|---|---|
| KONO `free:fast` | kono-router-1.onrender.com `/v1/chat/completions`, no auth | 200 in 62.7s (trivial prompt, openrouter/free) |
| KONO `free:auto` | same | 200 in 19.3s (~deepseek/deepseek-v4-flash) |
| KONO `free:code` | same | timed out at 150s on a small Rust task |
| KONO health/models | `/health`, `/v1/models` | 200 (29.6s cold / 1.3s); 31 endpoints available |
| Nokey `free:code/smart/fast` | custom connector helper | BLOCKED: authd 403 "credentials are not available to the sandbox; use privsep tool or policy allows sandbox" (S693585) |
| Local model | llama-server/ollama/ONNX on VM | none installed; HF cache holds whisper/HTDemucs only |
| Other connectors | connector search | no other connected chat-model API (Meta AI = chat history read) |
| Muse subagents | fan-out, disjoint ownership | backbone; already proven in rounds |

KONO verdict: usable as a **parallel drafting lane with hedging**, not
a primary builder — latency is 20-150s+ per call, so throughput comes
from concurrency (8+ packets in flight, staggered ~2s starts per the
429 rule, hedge to the next lane after 45s), never from single calls.

## Pipeline

1. `dispatch.py packetize --count 50` — incomplete-queue items become
   packets with disjoint owned files (`src/core/ai_live_pktNNN.rs`);
   shared files (mod.rs/commands.rs/registry.rs/ledger) are
   coordinator-only.
2. `dispatch.py run --lanes kono:free:fast,kono:free:auto,kono:free:smart
   --concurrency 8 --hedge-after 45` — races lanes per packet, first
   gate-passing draft wins; failures fall back to a Muse builder.
3. Gate: nonempty, no banned trivial class, no fake-static markers,
   rust block present, rustfmt parses, mentions live inputs. Then
   coordinator integrates (scaffold + ai_live_harness), ledger script,
   push, `cargo build --profile fast`.
4. Accounting: `tools/multi-ai/lane-ledger.jsonl` appends packets /
   accepted / wall / accepted-per-hour per run; `dispatch.py report`
   breaks wins down per lane. Lanes that don't earn their place get
   dropped from the rotation.

## Unblocks needing Michael / platform

- Nokey: connector credential policy must allow sandbox use (or a
  privsep tool) — until then every helper call 403s before network.
- KONO latency: provider keys re-added on the host (pre-persistence
  keys gone, per kono.md) would widen the endpoint pool and cut the
  20-150s tail; routing already tries all providers.
- Local lane: installing llama-server + a coder model on the VM would
  add a free always-on drafting lane; not done unprompted (disk/RAM).

## Live batch proof

See lane-ledger.jsonl + round report: 8 incomplete-queue packets raced
across kono free:fast/free:auto/free:smart at concurrency 8.

## Batch results 2027-01-01 (honest)

- Batch 1: 8 packets, concurrency 8, hedged 3 lanes: 0/8 accepted,
  199.7s. Cause A: agentic replies ("I'll explore the workspace").
  Fixed with DIRECT ANSWER ONLY framing (single-call proof: free:auto
  109s/7.6k chars real Rust, free:smart 150s plan+code).
- Batch 2: 8 packets, concurrency 8 hedged: 0/8, 234.2s. Cause B:
  KONO lanes share ONE provider pool — 24 concurrent heavy requests
  exhausted it (PROVIDERS_EXHAUSTED, openrouter 402 credits, timeouts).
- Batch 3: 6 packets, concurrency 3, sequential lane fallback: 0/6,
  265.9s, pool still exhausted (477-612 dispatch attempts/request).
- Defaults now concurrency 3, hedging off (fallback on failure only),
  gate rejects router-exhaustion text explicitly.
- Verdict: KONO is a real but fragile drafting lane — single/low-
  concurrency calls work; parallel load collapses the free pool.
  Maximal throughput today = Muse subagent fan-out (backbone, proven
  in parallel packet briefs) + KONO at low concurrency as bonus
  drafts + Nokey the moment sandbox credential policy allows.
  Provider keys/credits on KONO host are the unblock for true
  external parallelism.

## Free provider lanes (2027-01-01 15:33 CST: "setup many free connections")

Registry: `tools/multi-ai/providers.json`; `dispatch.py lanes` lists
status, `--lanes auto` round-robins connected/no-key lanes, lane form
`<slug>:<model>`. Direct lanes bypass KONO pool exhaustion. Connector
docs+helpers prepared for 8 providers under
`~/workspace/custom-connectors/custom.<slug>/` (surrogate credential,
key capture pending). Verified free tiers Jan 2027 (many stale guides
are wrong): NVIDIA NIM free prototype 40 RPM frontier models; Groq
free per-model 10 RPM/100 RPD/8K TPM (rotate 3 models); Gemini free
Flash-Lite ~500 RPD observed; OpenRouter :free 20 RPM/50 RPD;
Cloudflare Workers AI 10k Neurons/day (needs account_id too);
Cerebras $5/30-day trial w/ card; SiliconFlow/Fireworks $1 credits.
No free tier anymore: Mistral, HuggingFace, SambaNova, DeepInfra,
Together, Kimi, DeepSeek (recorded in providers.json).
No-key probes 2027-01-01: Pollinations anonymous 402 FREE_LIMIT
(30/day/network, exhausted), LLM7 429 quota_exceeded — opportunistic
lanes only, 429 cooldown wired in dispatcher. Batch proof: 2 packets
via auto lanes, 0 accepted in 3.9s (both no-key lanes exhausted);
keyed lanes pending Michael's secure key capture.

## Authenticated KONO re-probe 2027-01-01 (key connected)

Michael supplied the KONO key; it is stored as the `custom.kono-router`
connector credential (bearer header, host kono-router-1.onrender.com)
and reaches requests only via surrogate exchange through
`~/workspace/custom-connectors/custom.kono-router/bin/kono.py`.
dispatch.py `kono_call` now goes through that helper; no key in code,
env, or logs. Unlike Nokey, the surrogate exchange works from the
sandbox for this connector (health 200 in 1.87s, auth_enabled true,
366 model ids, 31 endpoints).

Authenticated lane probes (real small Rust task, DIRECT ANSWER ONLY):

| Lane | Result |
|---|---|
| free:auto / fast / code / smart (concurrency 4) | all HTTP 200 in 63-65s, 47-50k chars, no usable code (pool exhaustion text) |
| free:auto trivial | 200 in 21.2s but routed to an image model, returned an image link |
| free:reasoning | 200 in 62.9s, 79k exhaustion text (690 dispatch attempts) |
| services_json_apipie...::gpt-4o-mini | 200 in 61.2s, 75k exhaustion text (654 attempts) |
| opencode::glm-5.3-flash-free | 200 in 49.0s, correct Rust via openrouter/free fallback |

Verdict: authentication works but does NOT widen capacity. The key
authenticates to KONO itself; behind it is still the shared free
provider pool, which exhausts under parallel load exactly as
unauthenticated. Throughput change vs unauthenticated: none measured.
Keep KONO concurrency 2-3, no hedging, prefer specific model ids
(opencode::glm-5.3-flash-free) over free:* lanes, gate rejects
exhaustion text. True external parallelism still needs provider
keys/credits on the KONO host or direct provider lanes
(tools/multi-ai/providers.json).
- Authenticated packet batch 2027-01-01: 2 incomplete-queue packets,
  lanes kono:opencode::glm-5.3-flash-free + kono:free:auto,
  concurrency 2: 0/2 accepted, 504.2s wall (rejected drafts kept in
  results dir; gate held). Same acceptance as unauthenticated batches.
