| # | Feature | Why | First milestone |
|---|---|---|---|
| 1 | Language-server integration | Practical IDE support | Per-language LSP config, diagnostics, go-to-def/rename |
| 2 | AI change-review queue | Granular diff review/rollback | Accept/reject hunks, revert entire AI task |
| 3 | Workspace trust & plugin capabilities | Plugins have full FS/process access | Untrusted mode, declared permissions, sandbox later |
| 4 | Background, cancellable search | Large trees stall UI | Debounced workers, cancel stale, streaming results |
| 5 | Persistent AI conversations | Don't lose context on close | Local history, named sessions, resume/export |
| 6 | Integrated terminal & task runner | Build/test without leaving editor | PTY split terminal, named tasks, clickable errors |
| 7 | Git source-control panel | Plugin only shows status | Changed files, side-by-side diff, stage/unstage, commit |
| 8 | User-configurable MCP connections | Bridge doesn't manage external servers | Add/remove stdio/remote MCP, env credentials, allowlists |
| 9 | Debug-adapter support | Breakpoints for bugs static analysis misses | DAP launch configs, breakpoints, stack frames, locals |
| 10 | Custom keymaps & session restore | Terminal/mobile need different shortcuts | Editable bindings, conflict detection, restore tabs/splits |
| 11 | Avant-garde suite host wiring (AV-01..AV-20) | Cores implemented in `src/avant/`; surfaces still to call them | Agent-loop tournament/intent hooks, supervision museum/dreaming, editor skeleton/presence/sonification views (see docs/avant-garde.md) |
| 12 | Avant-garde 2027 host wiring (AV-21..AV-40) | Frontier/program-science/collective/guarantee cores implemented; surfaces still to call them | Local-server KV pool/masks/bit-plan, code-intel slice/invariant/localise commands, automation auctions/trails/harvest, CRDT sync transport (see docs/avant-garde-2027.md) |
| 13 | Avant-garde Everyday host wiring (AV-41..AV-60) | User-utility cores implemented (macros, keymaps, gestures, voice, clipboard ring, snippets, notes/links, recall, inbox, sprints, queues, renames, releases, tabsets, worktrees, harvesting); surfaces still to call them | Macro palette/recorder, keybinding settings planner, touch stroke pad, ASR hookup, capture tray, sprint chip, explorer batch-rename and worktree/tabset switchers (see docs/avant-garde-everyday.md) |
| 14 | Avant-garde Symbiotic host wiring (AV-61..AV-80) | Leverage cores implemented (API surface diffing, build replay, review triage, narration, archaeology, edit mining, anomaly/capacity/commit/portfolio optimisers, glossary, search rescue, tour, event rules, selection algebra, pattern forge, log compression, version solving, chorded text, transcript mining); surfaces still to call them | Diff/review panels (AV-61/63/64), build replay + version matrix (AV-62/78), history/tour views (AV-65/73), split-commit command (AV-69), automation settings (AV-74), multi-cursor algebra (AV-75) (see docs/avant-garde-symbiotic.md) |

| 15 | Agent Face Theatre host polish (AV-81) | Animated agent/sub-agent characters implemented in src/avant/faces.rs and rendered at the top of the agent panel from the transcript snapshot; expressions for thinking/speaking/tool work/plans/permissions/notices and delegate sub-agents | Panel stage rows wired; polish candidates: overwatch strip integration, phone-width mini stage (see docs/avant-garde-faces.md) |
| 16 | Paper Post Couriers (AV-82) | Paper-trail transcript view: pure core in src/avant/paper_post.rs (sheet headers/footers, courier route math); panel renders diffs as red/green lines on ruled sheets with margin rule and punched holes, user messages as ✉ paper slips, and an animated envelope route post → sub-agent couriers → lead | Panel sheets + courier row wired; polish candidates: envelope burst on delivery, per-courier satchel glyphs (see docs/avant-garde-paper-post.md) |
| 17 | Ultra Luxe Demoscene (AV-83) | Elite demo-scene presentation: pure core in src/avant/demoscene.rs (gradient ramps, chrome sheen, copper bars, plasma field, starfield); panel paints a copper header bar over the AV-81 stage, chrome faces, plasma cues/routes and sheet headers, gold envelope — semantic red/green untouched | Stage + sheets + route wired; polish candidates: vectorball bouncer for the envelope, raster-bar divider between turns (see docs/avant-garde-demoscene.md) |
The [agentic runtime map](ai-runtime.md) tracks twenty additional capabilities. The
named-conversation storage/resume API is implemented there; a conversation-picker
UI remains a separate roadmap item.
