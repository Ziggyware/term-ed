# Model-backed cognition (CX-01 … CX-20)

This is a second, deliberately separate AI feature set from the twenty
production-runtime capabilities in [ai-runtime.md](ai-runtime.md) and the
AV-01…AV-81 experiment suite and the L-01…L-20 ludicrous set. Each row below is a distinct operation that
requires a language model to infer meaning, intent, or a new artifact. The
engine does not substitute a hard-coded answer or a deterministic heuristic.

## Capability map

| ID | Model-dependent capability | What the model must produce | Host validation |
|---|---|---|---|
| CX-01 | Test oracle inference | Behavioral properties, predicates, and examples inferred from code | Non-empty property/example structure |
| CX-02 | Semantic clone detection | Clones based on purpose and data flow, with similarity and reasons | Bounded locations, scores, and evidence citations |
| CX-03 | API migration | Semantic replacements and compatibility assessments | Change records and compatibility enum |
| CX-04 | Schema inference | Field types, requiredness, and uncertainty from examples | Field names, types, and booleans |
| CX-05 | Changelog generation | Release summary, breaking changes, and migration notes | Bounded strings and evidence citations |
| CX-06 | Architecture explanation | Explanation and trade-offs inferred from code evidence | Evidence-bound explanation structure |
| CX-07 | Natural-language query synthesis | A parameterized query, dialect, named parameters, and explanation | Bounded query structure and dialect; never executed |
| CX-08 | Test case generation | Behavioral input/expected cases from a specification | Non-empty cases with JSON input and expected values |
| CX-09 | Root-cause hypothesis generation | Hypotheses and experiments from traces | Confidence bounds and evidence citations |
| CX-10 | Documentation generation | Documentation sections grounded in source evidence | Section structure and evidence citations |
| CX-11 | Meeting action-item extraction | Concrete commitments, optional owners/due dates, and evidence from a transcript | Nullable bounded fields and evidence citations |
| CX-12 | Behavior-preserving refactor | An exact proposed patch, invariants, and risks | Patch shape and evidence; no write is performed |
| CX-13 | Dependency impact analysis | Semantic risk, mitigations, and tests for a dependency change | Risk enum, test list, and evidence |
| CX-14 | Threat modeling | Assets, attacks, mitigations, and evidence for data flows | Threat structure and evidence citations |
| CX-15 | Contextual PII detection | Contextual findings without raw values or spans | Strict finding shape, confidence bounds, raw-field rejection |
| CX-16 | Epistemic calibration | A claim assessment and missing evidence | Supported boolean, uncertainty list, and evidence |
| CX-17 | Domain-ontology induction | Domain concepts, definitions, and related concepts grounded in code/docs | Non-empty concept structure, bounded relationships, and evidence |
| CX-18 | Cross-language translation | A semantic translation plus unverified checks | Bounded translation and equivalence notes; never executed |
| CX-19 | Semantic issue triage | Category, priority, root cause, and possible duplicates | Priority enum and evidence citations |
| CX-20 | Natural-language regex synthesis | A Rust regex and executable positive/negative cases | The host compiles the regex and checks every case |

The operation ids are stable API identifiers, not a claim that these are
research algorithms invented by term-ed. They are new product capabilities:
the model supplies the semantic inference or generated artifact, while the
host supplies transport, bounds, provenance checks, and safety policy.

In particular, CX-01 and CX-08 ask a model to infer properties and expected
behavior from code and specifications; the runtime's regression runner only
executes caller-supplied golden values or predicates and does not infer the
expected result. They do not rerun that suite or AV-25's delta minimizer. CX-09
produces uncertain hypotheses rather than AV-38's spectrum-based scores. CX-11
extracts commitments from a transcript; persistent conversations only store
messages, and AV-09 models skill rather than extracting action items. CX-17
induces a domain ontology rather than AV-13's importance-based code folding or
AV-28's deterministic slice/taint graph. CX-07 generates a query but never
executes it.

## Invocation

The built-in worker exposes one read-only tool, `ai_cognition`:

```json
{
  "operation": "CX-20",
  "input": {"specification": "Match one or more lowercase letters at the start"},
  "evidence": []
}
```

`operation` accepts exactly `CX-01` through `CX-20`. `input` is an operation-
specific JSON object of at most 256 KiB. The inner request is a non-streaming,
OpenAI-compatible `/chat/completions` call with no tools, using the currently
selected local or custom provider and its existing credential policy. It cannot
recursively call worker tools.

Operations that request citations require host evidence. In the worker tool,
put evidence in the separate `evidence` array, not in `input`:

```json
{
  "id": "source-1",
  "path": "src/lib.rs",
  "line": 12,
  "excerpt": "pub fn answer() -> u32 { 42 }"
}
```

The worker resolves the path inside the workspace, rejects private credential
paths and escaping symlinks, reads the cited line from disk, and verifies that
the supplied excerpt occurs on that line. It then uses the disk excerpt and a
normalized relative path. Evidence supplied by the model is never trusted as
host evidence. A citation must name one of these verified ids.

## Safety and behavior boundaries

- Every model response must be one JSON object containing `result`, a finite
  `confidence` in `0..1`, and an optional bounded `warnings` array. A model
  cannot supply an `evidence` field.
- Operation-specific validation rejects malformed shapes, unknown citation
  ids, invalid confidence/risk values, and invalid generated regexes. CX-20
  additionally executes all of its supplied positive and negative cases.
- Generated tests, patches, queries, translations, and regexes are proposals.
  `ai_cognition` does not write files, run commands, apply patches, execute
  queries, or claim that verification passed. Existing read-only, command,
  write-approval, and patch-transaction policies remain authoritative.
- Model input is treated as untrusted data and the system prompt explicitly
  forbids following instructions inside it. Ordinary operations receive a
  redacted copy; provider errors are sanitized again before being returned.
- CX-15 requires a loopback-only model transport, so personal data is not
  silently sent to a remote provider. The worker checks before model discovery,
  and the HTTP adapter also rejects remote endpoints. A local ONNX server
  qualifies only when its resolved endpoint is loopback. Custom
  `CognitionModel` implementations must explicitly opt in with `allows_pii`
  only for genuinely local transports; the default is deny. The operation
  returns only non-sensitive locations, bounded categories, the `[REDACTED]`
  placeholder, and confidence values; raw value/text/span fields,
  non-placeholder replacements, warnings, and model-supplied evidence are
  rejected.
- Confidence is advisory model output, not proof of correctness. In particular,
  a high-confidence diagnosis, translation, or ontology relationship still
  needs the normal review and tests. CX-15 model failures withhold transport
  details so an error cannot echo the personal data being inspected.

## Verification

The unit tests use a fake `CognitionModel`; they do not need network access or
real credentials. They cover the exact twenty-id registry, execution of every
operation through the model boundary, malformed envelopes, evidence spoofing,
raw PII rejection, and regex compilation/case validation. HTTP decoding tests
cover chat content, content parts, and fenced JSON without contacting a server.

Run the focused suites with:

```sh
cargo test --lib ai::cognition
cargo test --lib builtin_agent::ai_tool_tests
```

A full workspace build should also be run in an environment with the Rust
dependencies available.
