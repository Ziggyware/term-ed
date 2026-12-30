# Code Intelligence, Semantic Search & Unattended Review

Three features sharing one principle: cheap, checkable local analysis — never change code without user approval.

> When a language server is installed, completion, hover, diagnostics,
> navigation, rename and formatting come from it (LSP), with everything
> below as the silent fallback. See [intellisense.md](intellisense.md).

## Context Menu (`Ctrl+Shift+Space`)

Opens for the symbol under caret; type to filter, `Esc` to close.

| Action | Key | Behavior |
|---|---|---|
| Go to Definition | `F12` | Jump to declaration in open buffer |
| Find All References | `Shift+F12` | Whole-word search across project |
| Inspect Symbol | `Ctrl+F2` | Declaration count, use count, likely problems |
| Rename Symbol | `F2` | Rename every occurrence with preview |
| Copy File:Line | — | `path:line` name to clipboard |
| Extract Enclosing Block | — | Copy function to new buffer |
| Sort / Dedup Lines | — | Selection or whole buffer |

## Semantic Search (`Ctrl+Alt+F`)

Search: Find Related Code — hybrid retrieval over a persistent workspace index: BGE dense vectors (local ONNX encoder) fused with BM25 lexical ranking, MMR-diversified, optionally cross-encoder reranked. Finds code by what it does and by exact identifier. The same index injects retrieved context into agent prompts. See [local-inference.md](local-inference.md).

## Unattended Review

Agent: Review the Project for Obvious Bugs — analyzes project, lists findings. Nothing written without approval unless user opts into high-confidence fixes.

| Finding | Confidence | Rationale |
|---|---|---|
| Unbalanced brackets | High | File cannot parse |
| Block repeated verbatim | Medium | Almost always copy-paste error |
| Empty catch/except | Medium | Silently hides failures |
| TODO/FIXME/HACK | Low | May be intentional |
| Comment admitting bug | Low | Only human knows if still true |
| Declaration unused in file | Low | May be used elsewhere |

## Tests

cargo test --lib code_intel        # words, definitions, rename refusals
cargo test --lib embeddings        # chunking, BM25/RRF/MMR ranking, quantization
cargo test --lib autofix           # each finding, approval rules
cargo test --lib a2a               # task lifecycle, capability negotiation
python3 -m unittest discover -s local_inference/tests   # server tests
