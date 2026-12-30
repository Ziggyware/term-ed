# termed

A terminal code editor that looks and feels like the Visual Studio C# editor, for any language.

## Overview
termed is a lightweight terminal-based code editor with a familiar VS C# look and feel, featuring:
- Multiple language support with syntax highlighting and auto‑indentation.
- Powerful find/replace, fuzzy file search, and ZIP‑as‑folder navigation.
- Built‑in AI agent for natural‑language editing and commands, running on local ONNX inference by default (chat `onnx-community/Qwen2.5-Coder-0.5B-Instruct`, embeddings `Xenova/bge-small-en-v1.5`; see [docs/local-inference.md](docs/local-inference.md)) (no API key, no network after the first model download; termed automatically starts and manages the embedded chat/embeddings server and its Python environment — nothing to launch by hand).
- Cross‑platform: works on desktop terminals and phones (e.g., Termux, Blink).

## Install

**From crates.io**
```sh
cargo install termed
```

**From source**
```sh
cargo install --path .
```

On Android (Termux):
```sh
pkg install rust git clang
cargo install --path .
```

## Keybindings
| Action | Keys |
|---|---|
| Quick open | `Ctrl+P` |
| Command palette | `Ctrl+Shift+P`, `F1` |
| Save / save all | `Ctrl+S` / `Ctrl+K S` |
| New file / close tab / quit | `Ctrl+N` / `Ctrl+W` / `Ctrl+Q` |
| Next / previous tab | `Ctrl+PgDn` / `Ctrl+PgUp` |
| Toggle / focus explorer | `Ctrl+B` / `Ctrl+E` |
| Find / replace | `Ctrl+F` / `Ctrl+H` |
| Find in files | `Ctrl+Shift+I` |
| Plugin manager | `Ctrl+Alt+P` |
| Settings | `Ctrl+,` |
| AI agent panel | `Ctrl+K A` |
| Completion (IntelliSense/LSP) | `Ctrl+Space` |

## Key Features
- **VS C# look & feel**: dark theme, bracket pairing, indent guides.
- **Extensive language support**: 192 languages, auto‑indent, smart block expansion.
- **Rich media**: inline image previews, ZIP folders, ZIP image previews.
- **Advanced search**: fuzzy match, regex, whole word, case‑sensitive.
- **Plugins & AI**: custom commands, built‑in AI agent, host tool integration, and a modern agentic runtime (see [the twenty-capability map](docs/ai-runtime.md)).
- **Avant‑garde suite (AV‑01…AV‑20)**: counterfactual future tournaments, causal time‑travel history, an intent clarifier, a failure museum, idle‑time dreaming, trade‑off sliders, an interruption thermostat with flow‑state guard, apprenticeship scaffolding, serendipity, workspace prognostics, debt‑interest accrual, semantic skeleton reading, a documentation drift sentinel, cross‑project pollination, energy‑aware choreography, structure sonification, polyphonic lanes, presence ghosts, and dwell‑to‑invoke intent — see [docs/avant-garde.md](docs/avant-garde.md).
- **Avant‑garde 2027 (AV‑21…AV‑40)**: paged KV‑cache allocation with copy‑on‑write forks, constrained‑decoding masks, an equality‑saturation engine, type‑directed synthesis, ddmin, invariant mining, interval interpretation, slicing/taint, an RGA CRDT, auction delegation, digital pheromones, Bradley–Terry preference harvest, conformal prediction sets, DPP selection, RFT trace harvesting, intent merge, move‑aware diffs, Ochiai spectrum localisation, mixed‑precision bit planning, and a federated zCDP accountant — see [docs/avant-garde-2027.md](docs/avant-garde-2027.md).
- **Avant‑garde Everyday (AV‑41…AV‑60)**: a personal macro deck, a conflict-free keymap chord planner, direction-aware stroke commands, an opt-in reading lens, a voice command grammar, a smart clipboard ring, a snippet engine, anchored notes, [[wiki-link]] graphs, frecency ranking, plain-language error translation, spaced-recall cards, a capture inbox, focus sprints, a reading queue, collision-safe batch renames, release-note composition, named tabsets, a git worktree switchboard, and a context link harvester — see [docs/avant-garde-everyday.md](docs/avant-garde-everyday.md).
- **Avant‑garde Symbiotic (AV‑61…AV‑80)**: an API surface cartographer, a hermetic build replay planner, a review triage heatmap, a diff narration director, code archaeology, query-by-example edit mining, a workspace anomaly sentinel, capacity/deadline packing, an atomic commit splitter, an exact refactor portfolio optimizer, a living glossary miner, zero-result search rescue, a codebase tour director, an event rule daemon, selection algebra, pattern forging, an incident log compressor, a version matrix solver, a chorded text engine, and a transcript-to-tasks extractor — see [docs/avant-garde-symbiotic.md](docs/avant-garde-symbiotic.md).
- **Agent Face Theatre (AV‑81)**: expressive animated characters for the agent and its sub-agents in the agent panel — faces that ponder, talk, strain over tools, celebrate landed work, worry at failures, widen at permission prompts, swell with pride as plans complete, and doze when idle, with delegated helpers joining the cast — see [docs/avant-garde-faces.md](docs/avant-garde-faces.md).
- **Paper Post Couriers (AV‑82)**: the transcript as a paper trail — doc edits filed as red/green lines on ruled sheets with a red margin rule, punched holes and stamp footers, user messages arriving as paper slips, and sub-agents animating as couriers hauling an envelope from the post to the lead — see [docs/avant-garde-paper-post.md](docs/avant-garde-paper-post.md).
- **Ultra Luxe Demoscene (AV‑83)**: an elite demo-scene repaint of the panel presentation — chrome-sheened faces, a scrolling copper-bar header stamped `✦ 32K ULTRA LUXE ✦`, living plasma fields over cues and routes, and a starfield trailing the lead, while diff red/green semantics stay untouched — see [docs/avant-garde-demoscene.md](docs/avant-garde-demoscene.md).
- **IntelliSense/LSP**: completion, hover, signature help, go-to-definition, references, rename, diagnostics, inlay hints and Cargo dependency intelligence via language servers (rust-analyzer, TypeScript, Pyright, gopls, clangd, csharp-ls, Taplo, JSON/YAML), with built-in fallback — see [docs/intellisense.md](docs/intellisense.md).
- **Ludicrous AI (L‑01…L‑20)**: intent compiler, counterfactual branching, proof-carrying edits, semantic time machine, living specification, adversarial twin, cost/latency oracle, memory palace, skill forge, whole-repo refactor preview, bug oracle, test synthesizer, dependency surgeon, performance prophet, natural-language debugger, architecture cartographer, ghost completion, meeting-to-code, self-healing build, and sovereignty dashboard — palette commands `AI L-01`…`AI L-20`, see [docs/ludicrous-ai.md](docs/ludicrous-ai.md).
- **Phone‑friendly layout**: adaptable to small terminals.

---

For more details, see the [docs](docs/).