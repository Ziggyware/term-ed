# Agentic AI runtime

This document maps the twenty production-oriented AI improvements added to
term-ed. They are distinct engineering capabilities, not a claim that term-ed
has invented a research algorithm. Existing local ONNX inference, ACP agents,
hybrid retrieval, delegation, risk permissions, AEP patches, and streamed
response recovery remain separate features. A separate model-backed
cognition suite, CX-01…CX-20, is documented in
[ai-cognition.md](ai-cognition.md).

## Capability map

| # | Capability | Implementation and integration |
|---|---|---|
| 1 | Dependency-aware DAG planning | `ai::Plan` validates ids, dependencies, and cycles and computes parallel topological levels. The read-only `ai_plan` tool exposes validation to the agent. |
| 2 | Resumable run checkpoints | `ai::CheckpointStore` writes bounded, redacted JSON checkpoints through an atomic sibling-file replace and verifies completed dependencies before resume. |
| 3 | Deterministic verification gates | `ai::VerificationGate` runs a bounded verify/feedback/retry loop over real exit codes; a model's claim of success is not a passing check. |
| 4 | Adversarial, evidence-bound review | `ai::ReviewReport` validates path/line/message/evidence, parses structured reviewer output, and detects high-risk diff patterns. `ai_review` and `ai::review_prompt` are available. |
| 5 | Regression and property evaluation | `ai::RegressionSuite` runs golden examples and generated boundary/property cases with explicit failure reports. |
| 6 | Adaptive context compaction | `ai::ContextCompressor` preserves the current goal and complete assistant/tool exchanges, adds an omission marker, and enforces byte budgets. The built-in worker and `ai_compact` use it. |
| 7 | Multi-query retrieval | `ai::QueryPlanner` retains the original query, expands clauses, and creates or accepts a bounded hypothetical passage. `embeddings::context_snippets_cached` searches the original/clause queries plus that HyDE-style hint, fuses hit lists by RRF, then reranks; the hint is never cited as evidence. |
| 8 | Retrieval provenance and citations | `ai::SourceRef` and `ai::ProvenanceLedger` bind claims to source locations, reject unknown sources, and detect stale workspace revisions. |
| 9 | Secret and credential redaction | `ai::redact_text`/`redact_value` remove explicit secrets and common credential shapes without retaining values in findings. Provider error sanitization and `ai_redact` use it. |
| 10 | Untrusted-content trust boundaries | `ai::TrustBoundary` wraps source material, detects instruction-injection signals, and quarantines suspicious content. The worker applies quarantine inside the established untrusted-context tag. |
| 11 | Scoped least-privilege capabilities | `ai::CapabilityPolicy` supports tool allow/deny sets, read-only enforcement, workspace roots, and narrowing for delegation. The built-in dispatch wrapper authorizes before execution. |
| 12 | Tamper-evident audit telemetry | `ai::AuditLog` provides bounded, redacted, hash-chained events and verification/export. The runtime records tool outcomes with metadata rather than source contents. The chain is an integrity check, not a cryptographic signature. |
| 13 | Idempotent tool replay protection | `ai::IdempotencyGuard` fingerprints tool name and canonical arguments, expires entries, and suppresses duplicate successful non-idempotent calls within a turn. Authorization still runs before replay. |
| 14 | Transactional dry-run patches | `ai::PatchTransaction` validates exact edits and duplicate paths, previews complete multi-file changes, applies in memory atomically, and provides best-effort disk rollback. `ai_patch` defaults to `dry_run: true` and uses existing write governance for real writes. |
| 15 | Failure circuit breaking | `ai::CircuitBreaker` opens after consecutive failures and enforces a cooldown. The built-in turn loop checks it before further model/tool steps. |
| 16 | Cost/latency/quality model routing | `ai::ModelRouter` applies explicit eligibility constraints and measured profile values, with sticky-model preference and alternatives. `ai_route` exposes the decision logic. |
| 17 | Adaptive decoding | `ai::AdaptiveSampler` adjusts temperature, nucleus, top-k, and min-p using finalization/risk/uncertainty. Ordinary local turns retain configured values; final answers are deterministic. |
| 18 | Persistent named conversations | `ai::ConversationStore` provides bounded, atomic save/load/list/export/import/resume for named JSON conversations with traversal-safe ids and redacted messages/summaries. This is the storage/runtime API; the editor's conversation-picker UI is not changed by this patch. |
| 19 | Offline agent evaluation | `ai::EvalHarness` reports task success, safety violations, mean latency, and cost against golden cases and budgets. `ai_evaluate` evaluates explicitly supplied observations and never claims they came from a real run. |
| 20 | Evidence-weighted multi-agent consensus | `ai::ConsensusResolver` requires independent agreement, weights confidence, retains dissent, and rejects ties/unsupported answers. `ai_consensus` exposes the resolver. |

## Safety and integration boundaries

- Model-produced plans, reviews, routes, and proposals are inputs to validation;
  they are not automatically trusted as facts or permissions.
- `ai_patch` accepts UTF-8 workspace text only. Unsafe paths, symlink escapes,
  private credential paths, ambiguous edits, and duplicate patch paths fail
  before a write. Real patches obtain all existing write verdicts before the
  transaction starts.
- Audit hashing is deliberately dependency-free FNV-1a for accidental-edit and
  replay detection. It is not a substitute for cryptographic signatures or OS
  access control.
- Conversation and checkpoint stores require callers to choose a bounded local
  path. The model cannot supply an arbitrary store path through these APIs.
- The new tools are read-only except `ai_patch`; existing read-only and command
  policies remain in force as a second layer of enforcement.

## Verification

Run the Rust unit and integration suites with:

```sh
cargo test --lib ai::
cargo test
```

The tests cover DAG cycles, checkpoint dependency violations, bounded retries,
review evidence, regression failures, compaction/tool adjacency, stale
citations, redaction, injection quarantine, policy narrowing, audit tampering,
idempotent replay, patch atomicity, circuit recovery, routing constraints,
adaptive sampling, conversation round trips, evaluation metrics, and consensus.
