//! The avant-garde suite: twenty improvements that deliberately sit
//! *outside* the safety/planning programme currently in flight
//! (DAG planning, checkpoints, verification gates, review/test
//! feedback, adaptive context compaction, query planning,
//! provenance, redaction, trust boundaries, scoped permissions,
//! audited/idempotent tools, dry-run patches, run cancellation,
//! model routing, adaptive sampling, persistent conversations and
//! evaluation).
//!
//! Each module is a pure, deterministic core with its own tests; the
//! host (agent loop, supervision ledger, editor UI) calls them from
//! the integration points documented in `docs/avant-garde.md`.
//! Features are individually disable-able via
//! [`crate::config::AvantConfig::disabled`] using their `AV-NN` id.
//!
//! AV-21..AV-40 (`docs/avant-garde-2027.md`) extend the suite with
//! frontier-inference, program-science, collective-intelligence and
//! guarantee machinery; the original twenty are catalogued in
//! `docs/avant-garde.md`. AV-41..AV-60
//! (`docs/avant-garde-everyday.md`) turn the suite toward the user:
//! macros, keymaps, gestures, reading and voice surfaces, captures,
//! sprints, queues, renames, tabsets and worktrees. AV-61..AV-80
//! (`docs/avant-garde-symbiotic.md`) reach for larger leverage:
//! API-surface cartography, hermetic replay, review triage, change
//! narration, edit mining, anomaly/capacity/commit/portfolio
//! optimisers, event rules, selection algebra, pattern forging,
//! version solving, chorded text, and transcript mining. AV-81
//! (`docs/avant-garde-faces.md`) gives the agent and its sub-agents
//! expressive animated faces that act out thinking, speaking, tool
//! work, plans, permissions, and delegation in the panel header.
//! AV-82 (`docs/avant-garde-paper-post.md`) turns the transcript
//! into a paper trail: edits as red/green lines on ruled sheets
//! with margins, messages as paper slips, and sub-agents as
//! couriers hauling envelopes from the post to the lead. AV-83
//! (`docs/avant-garde-demoscene.md`) repaints the presentation
//! rows in elite demo-scene luxe: chrome sheens, copper bars,
//! plasma fields, and starfields over the stage and sheets.

pub mod attention;
pub mod debt;
pub mod demoscene;
pub mod dreaming;
pub mod drift;
pub mod dwell;
pub mod energy;
pub mod immune;
pub mod intent;
pub mod learning;
pub mod pollination;
pub mod polyphony;
pub mod presence;
pub mod prognostics;
pub mod serendipity;
pub mod skeleton;
pub mod sliders;
pub mod sonify;
pub mod speculation;
pub mod time_travel;
// AV-41..AV-60 — everyday utility & user empowerment
// (see docs/avant-garde-everyday.md).
pub mod anchored;
pub mod clipboard_ring;
pub mod errtranslate;
pub mod focus;
pub mod frecency;
pub mod gestures;
pub mod harvest;
pub mod inbox;
pub mod keymap;
pub mod links;
pub mod macros;
pub mod reading;
pub mod reading_queue;
pub mod recall;
pub mod releases;
pub mod rename;
pub mod snippets;
pub mod tabsets;
pub mod voice;
pub mod worktrees;
// AV-61..AV-80 — symbiotic systems: larger leverage for coupled
// human/agent/workspace loops (see docs/avant-garde-symbiotic.md).
pub mod anomaly;
pub mod api_surface;
pub mod archaeology;
pub mod build_replay;
pub mod capacity;
pub mod chorded_text;
pub mod commit_splitter;
pub mod event_rules;
pub mod example_miner;
pub mod faces;
pub mod glossary;
pub mod log_timeline;
pub mod narration;
pub mod paper_post;
pub mod pattern_forge;
pub mod refactor_portfolio;
pub mod review_triage;
pub mod search_rescue;
pub mod selection_algebra;
pub mod tour;
pub mod transcript_tasks;
pub mod version_matrix;
// AV-21..AV-40 — 2027 continuation (see docs/avant-garde-2027.md).
pub mod auction;
pub mod bitplan;
pub mod conformal;
pub mod constrained;
pub mod crdt;
pub mod ddmin;
pub mod dependency;
pub mod dpp;
pub mod egraph;
pub mod federated;
pub mod harvester;
pub mod intent_merge;
pub mod intervals;
pub mod invariants;
pub mod movediff;
pub mod paged_kv;
pub mod pheromone;
pub mod preference;
pub mod sbfl;
pub mod synthesis;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AvantFeature {
    pub id: &'static str,
    pub name: &'static str,
    pub suite: &'static str,
    pub summary: &'static str,
    /// The in-flight item this feature is most easily confused with,
    /// and therefore the one its docs must distinguish from.
    pub nearest_in_flight: &'static str,
}

/// The eighty-three avant-garde improvements, in AV-01..AV-83 order.
pub const FEATURES: &[AvantFeature] = &[
    AvantFeature {
        id: "AV-01",
        name: "Counterfactual Futures Tournament",
        suite: "Speculation & Time",
        summary: "Mutually exclusive candidate futures compete in a Pareto tournament before any of them is executed.",
        nearest_in_flight: "DAG planning",
    },
    AvantFeature {
        id: "AV-02",
        name: "Causal Time-Travel Graph",
        suite: "Speculation & Time",
        summary: "Branching edit-history graph: undo navigates time instead of destroying it; branches reunite at their LCA.",
        nearest_in_flight: "checkpoints",
    },
    AvantFeature {
        id: "AV-03",
        name: "Intent Lattice Clarifier",
        suite: "Speculation & Time",
        summary: "Asks the one clarifying question with maximum information gain — or proceeds silently when the lattice is peaked.",
        nearest_in_flight: "query planning",
    },
    AvantFeature {
        id: "AV-04",
        name: "Failure Museum",
        suite: "Speculation & Time",
        summary: "Cross-run immune memory of past failures; new steps resembling old disasters raise decaying warnings.",
        nearest_in_flight: "evaluation",
    },
    AvantFeature {
        id: "AV-05",
        name: "Opportunistic Dreaming",
        suite: "Speculation & Time",
        summary: "Idle-time consolidation that mines recurring episodes into reusable skills and reports stale ones.",
        nearest_in_flight: "adaptive context compaction",
    },
    AvantFeature {
        id: "AV-06",
        name: "What-If Trade-off Sliders",
        suite: "Cognition & Attention",
        summary: "A five-axis preference vector (speed/correctness/brevity/autonomy/novelty) mapped onto concrete agent conduct.",
        nearest_in_flight: "model routing",
    },
    AvantFeature {
        id: "AV-07",
        name: "Interruption Thermostat",
        suite: "Cognition & Attention",
        summary: "Attention-aware notice batching: urgency vs current activity, with coalesced digests.",
        nearest_in_flight: "run cancellation",
    },
    AvantFeature {
        id: "AV-08",
        name: "Flow-State Guard",
        suite: "Cognition & Attention",
        summary: "Typing-rhythm classifier that protects deep flow from everything except true urgency.",
        nearest_in_flight: "adaptive sampling",
    },
    AvantFeature {
        id: "AV-09",
        name: "Apprenticeship Scaffolding Decay",
        suite: "Cognition & Attention",
        summary: "Per-concept mastery model fading explanation depth from walkthrough to silence as skill grows.",
        nearest_in_flight: "persistent conversations",
    },
    AvantFeature {
        id: "AV-10",
        name: "Serendipity Engine",
        suite: "Cognition & Attention",
        summary: "Budgeted, exposure-penalised useful tangents that break the retrieval filter bubble.",
        nearest_in_flight: "query planning",
    },
    AvantFeature {
        id: "AV-11",
        name: "Workspace Prognostics",
        suite: "Living Workspace",
        summary: "A digital twin forecasting hot files and breakage risk from churn, co-change and failing tests.",
        nearest_in_flight: "query planning",
    },
    AvantFeature {
        id: "AV-12",
        name: "Tech-Debt Interest Accrual",
        suite: "Living Workspace",
        summary: "Debt items compound daily; the portfolio ranks the most expensive unfixed wart first.",
        nearest_in_flight: "evaluation",
    },
    AvantFeature {
        id: "AV-13",
        name: "Semantic Skeleton Reader",
        suite: "Living Workspace",
        summary: "Importance-ordered folding for humans: entry points and focus survive any line budget.",
        nearest_in_flight: "adaptive context compaction",
    },
    AvantFeature {
        id: "AV-14",
        name: "Living Documentation Drift Sentinel",
        suite: "Living Workspace",
        summary: "Continuous radar for stale doc claims: missing symbols, changed signatures, unverified seasons.",
        nearest_in_flight: "verification gates",
    },
    AvantFeature {
        id: "AV-15",
        name: "Cross-Project Pollination",
        suite: "Living Workspace",
        summary: "Proven patterns from one repo proposed as transplants where another repo has a matching gap.",
        nearest_in_flight: "persistent conversations",
    },
    AvantFeature {
        id: "AV-16",
        name: "Energy-Aware Choreography",
        suite: "Body, People & Senses",
        summary: "Battery- and thermal-aware scheduling: deferrable work waits for a cooler, plugged-in moment.",
        nearest_in_flight: "model routing",
    },
    AvantFeature {
        id: "AV-17",
        name: "Sonification of Structure",
        suite: "Body, People & Senses",
        summary: "Nesting depth, brackets and diagnostics mapped to a pentatonic audio grammar for eyes-free navigation.",
        nearest_in_flight: "review/test feedback",
    },
    AvantFeature {
        id: "AV-18",
        name: "Polyphonic Lane Assignment",
        suite: "Body, People & Senses",
        summary: "Concurrent writers take musical lanes (melody/harmony/bass/percussion); collisions resolve by priority.",
        nearest_in_flight: "scoped permissions",
    },
    AvantFeature {
        id: "AV-19",
        name: "Presence Ghosts",
        suite: "Body, People & Senses",
        summary: "Expiring ambient presence records: who is where, on which line, doing what.",
        nearest_in_flight: "trust boundaries",
    },
    AvantFeature {
        id: "AV-20",
        name: "Dwell-to-Invoke Ambient Intent",
        suite: "Body, People & Senses",
        summary: "Cursor-rest timing infers micro-intents (explain/refactor/test/search) with no prompt box at all.",
        nearest_in_flight: "persistent conversations",
    },
    AvantFeature {
        id: "AV-21",
        name: "Paged KV Cache Allocator",
        suite: "Frontier Inference",
        summary: "Block pool with refcounts, content-hash prefix reuse and copy-on-write forks for the local server's KV cache.",
        nearest_in_flight: "model routing",
    },
    AvantFeature {
        id: "AV-22",
        name: "Constrained-Decoding Mask Compiler",
        suite: "Frontier Inference",
        summary: "Compiles grammars to DFAs emitting per-step token masks, so small local models cannot produce unparseable output.",
        nearest_in_flight: "adaptive sampling",
    },
    AvantFeature {
        id: "AV-23",
        name: "Equality-Saturation Engine",
        suite: "Program Science",
        summary: "E-graph saturation over algebraic laws with cheapest-term extraction for expression simplification.",
        nearest_in_flight: "DAG planning",
    },
    AvantFeature {
        id: "AV-24",
        name: "Type-Directed Component Synthesis",
        suite: "Program Science",
        summary: "Enumerates well-typed programs from a component library by increasing size and cost — construction, not retrieval.",
        nearest_in_flight: "query planning",
    },
    AvantFeature {
        id: "AV-25",
        name: "Delta Debugging (ddmin)",
        suite: "Program Science",
        summary: "Shrinks failing inputs to 1-minimal subsets against a host oracle.",
        nearest_in_flight: "evaluation",
    },
    AvantFeature {
        id: "AV-26",
        name: "Invariant Miner",
        suite: "Program Science",
        summary: "Daikon-style mining of constants, ranges and relations from execution samples.",
        nearest_in_flight: "verification gates",
    },
    AvantFeature {
        id: "AV-27",
        name: "Interval Abstract Interpreter",
        suite: "Program Science",
        summary: "Provable-range warnings (div-by-zero, overflow, undefined vars) over a straight-line IR.",
        nearest_in_flight: "verification gates",
    },
    AvantFeature {
        id: "AV-28",
        name: "Dependency Lens: Slicing & Taint",
        suite: "Program Science",
        summary: "Backward/forward program slices and flow-sensitive taint propagation over one def/use graph.",
        nearest_in_flight: "scoped permissions",
    },
    AvantFeature {
        id: "AV-29",
        name: "RGA Sequence CRDT",
        suite: "Collective Intelligence",
        summary: "Offline multi-device convergence: tombstoned replicated growable array with deterministic materialisation.",
        nearest_in_flight: "persistent conversations",
    },
    AvantFeature {
        id: "AV-30",
        name: "Contract-Net Auction Delegation",
        suite: "Collective Intelligence",
        summary: "Sealed-bid second-price auctions assign delegated tasks to the best capability/load/price bid.",
        nearest_in_flight: "DAG planning",
    },
    AvantFeature {
        id: "AV-31",
        name: "Digital Pheromones",
        suite: "Collective Intelligence",
        summary: "Stigmergic trails with deposit, penalisation and evaporation biasing routing toward proven paths.",
        nearest_in_flight: "workspace prognostics",
    },
    AvantFeature {
        id: "AV-32",
        name: "Bradley-Terry Preference Harvest",
        suite: "Collective Intelligence",
        summary: "Online pairwise ratings learn the user's edit-style taste from accept/reject outcomes.",
        nearest_in_flight: "evaluation",
    },
    AvantFeature {
        id: "AV-33",
        name: "Conformal Prediction Sets",
        suite: "Guarantees & Reconciliation",
        summary: "Split-conformal quantiles give any scorer distribution-free coverage-guaranteed candidate sets.",
        nearest_in_flight: "evaluation",
    },
    AvantFeature {
        id: "AV-34",
        name: "DPP Diverse Selection",
        suite: "Guarantees & Reconciliation",
        summary: "Greedy determinantal selection balancing quality against joint diversity.",
        nearest_in_flight: "review/test feedback",
    },
    AvantFeature {
        id: "AV-35",
        name: "Rejection-Sampling Trace Harvester",
        suite: "Collective Intelligence",
        summary: "Builds deduped, quality-weighted, deterministically split RFT training pairs from verified traces.",
        nearest_in_flight: "persistent conversations",
    },
    AvantFeature {
        id: "AV-36",
        name: "Intent Merge",
        suite: "Guarantees & Reconciliation",
        summary: "Semantic three-way merge over symbol tables; only divergent edits conflict.",
        nearest_in_flight: "dry-run patches",
    },
    AvantFeature {
        id: "AV-37",
        name: "Move-Aware Diff",
        suite: "Guarantees & Reconciliation",
        summary: "Assignment-based detection of moved-and-edited lines beneath the line differ.",
        nearest_in_flight: "dry-run patches",
    },
    AvantFeature {
        id: "AV-38",
        name: "Spectrum Localizer (Ochiai)",
        suite: "Program Science",
        summary: "Ranks lines by execution-spectrum suspiciousness — the localisation instrument agents lack.",
        nearest_in_flight: "review/test feedback",
    },
    AvantFeature {
        id: "AV-39",
        name: "Mixed-Precision Bit Planner",
        suite: "Frontier Inference",
        summary: "Per-layer bit allocation under memory and quality budgets for on-device loads.",
        nearest_in_flight: "model routing",
    },
    AvantFeature {
        id: "AV-40",
        name: "Federated Exchange (zCDP Accountant)",
        suite: "Collective Intelligence",
        summary: "Differential-privacy budget accounting and clipping/noise helpers for cross-device learning.",
        nearest_in_flight: "redaction",
    },
    AvantFeature {
        id: "AV-41",
        name: "Personal Macro Deck",
        suite: "Hands, Voice & Text",
        summary: "Recordable named command sequences with ${variable} holes, validation against known commands, and replay plans with repeats — workflows the user teaches once.",
        nearest_in_flight: "audited/idempotent tools",
    },
    AvantFeature {
        id: "AV-42",
        name: "Keymap Chord Planner",
        suite: "Hands, Voice & Text",
        summary: "Canonicalises chord spellings and sequences, reports exact conflicts and prefix shadows, and suggests the cheapest unclaimed chord by finger-travel cost.",
        nearest_in_flight: "scoped permissions",
    },
    AvantFeature {
        id: "AV-43",
        name: "Stroke Command Pad",
        suite: "Hands, Voice & Text",
        summary: "Direction-preserving $1-style recognition of user-drawn stroke templates for touch and trackpad command entry.",
        nearest_in_flight: "adaptive sampling",
    },
    AvantFeature {
        id: "AV-44",
        name: "Reading Lens",
        suite: "Eyes & Reading",
        summary: "Opt-in emphasis-ratio and line-spacing profiles for text-heavy surfaces — a preference surface, with no medical claims attached.",
        nearest_in_flight: "adaptive context compaction",
    },
    AvantFeature {
        id: "AV-45",
        name: "Voice Command Grammar",
        suite: "Hands, Voice & Text",
        summary: "Filler-tolerant spoken-command templates with slots and rest capture, matched by backtracking from any ASR transcript.",
        nearest_in_flight: "persistent conversations",
    },
    AvantFeature {
        id: "AV-46",
        name: "Smart Clipboard Ring",
        suite: "Hands, Voice & Text",
        summary: "Typed, deduplicated clipboard history (code/path/URL/numbers/text) with context-aware paste candidates and line transforms.",
        nearest_in_flight: "persistent conversations",
    },
    AvantFeature {
        id: "AV-47",
        name: "Snippet Engine",
        suite: "Hands, Voice & Text",
        summary: "User-owned snippet expansion with tabstops, defaults, mirrored stops, $0 final cursor, and host variables.",
        nearest_in_flight: "query planning",
    },
    AvantFeature {
        id: "AV-48",
        name: "Anchored Notes",
        suite: "Notes & Memory",
        summary: "Margin notes whose line anchors follow inserts and deletes; covering deletions orphan explicitly instead of silently repointing.",
        nearest_in_flight: "persistent conversations",
    },
    AvantFeature {
        id: "AV-49",
        name: "Personal Knowledge Links",
        suite: "Notes & Memory",
        summary: "Parses [[wiki-links]] into a navigable graph with backlinks, broken-link detection, and orphan notes.",
        nearest_in_flight: "query planning",
    },
    AvantFeature {
        id: "AV-50",
        name: "Frecency Ranker",
        suite: "Notes & Memory",
        summary: "Frequency × exponential-recency scoring floats habitual commands, searches, and files to the top of quick-open surfaces.",
        nearest_in_flight: "query planning",
    },
    AvantFeature {
        id: "AV-51",
        name: "Error Translator",
        suite: "Help & Diagnosis",
        summary: "Translates rustc codes, cargo failures, permission/connection problems, and crashes into a plain summary, extracted code/location, and one concrete next action.",
        nearest_in_flight: "review/test feedback",
    },
    AvantFeature {
        id: "AV-52",
        name: "Spaced Recall Deck",
        suite: "Notes & Memory",
        summary: "SM-2-style spaced-repetition cards for APIs, conventions, and codebase facts, with due queues and workload forecasts.",
        nearest_in_flight: "persistent conversations",
    },
    AvantFeature {
        id: "AV-53",
        name: "Capture Inbox",
        suite: "Capture & Focus",
        summary: "One-keystroke capture tray with shape-based kind/priority guesses, snooze, and priority-then-due triage order.",
        nearest_in_flight: "persistent conversations",
    },
    AvantFeature {
        id: "AV-54",
        name: "Focus Sprint",
        suite: "Capture & Focus",
        summary: "User-set work/break timeboxes with a phase state machine and verbatim distraction parking — the user's contract, not passive flow sensing.",
        nearest_in_flight: "run cancellation",
    },
    AvantFeature {
        id: "AV-55",
        name: "Reading Queue",
        suite: "Eyes & Reading",
        summary: "A later-list for files, URLs, and books with reading-time estimates, progress tracking, and value-density suggestions.",
        nearest_in_flight: "persistent conversations",
    },
    AvantFeature {
        id: "AV-56",
        name: "Batch Rename Planner",
        suite: "Files & Projects",
        summary: "Collision-safe filesystem rename plans: chains ordered destination-first, cycles detoured via temporary names, conflicts reported before anything moves.",
        nearest_in_flight: "dry-run patches",
    },
    AvantFeature {
        id: "AV-57",
        name: "Release Composer",
        suite: "Files & Projects",
        summary: "Conventional-commit subjects grouped into Markdown changelogs with a breaking-changes section and a suggested semver bump.",
        nearest_in_flight: "provenance",
    },
    AvantFeature {
        id: "AV-58",
        name: "Named Tabsets",
        suite: "Workspace Contexts",
        summary: "Multiple named editor contexts (tabs, cursors, pins, active tab) with merge/replace restore plans and set diffs.",
        nearest_in_flight: "persistent conversations",
    },
    AvantFeature {
        id: "AV-59",
        name: "Worktree Switchboard",
        suite: "Files & Projects",
        summary: "Parses git worktree porcelain output, lists switchable trees, flags prune-safe candidates, and plans checked `worktree add` argv.",
        nearest_in_flight: "checkpoints",
    },
    AvantFeature {
        id: "AV-60",
        name: "Context Link Harvester",
        suite: "Help & Diagnosis",
        summary: "Extracts URLs, file:line references, paths, and emails from logs and prose, deduplicated and frequency-ordered with first-occurrence locations.",
        nearest_in_flight: "query planning",
    },
    AvantFeature {
        id: "AV-61",
        name: "API Surface Cartographer",
        suite: "Program Science",
        summary: "Extracts normalised public declarations across Rust, TypeScript, and Python and diffs two surfaces to classify additions, removals, and breaking signature changes.",
        nearest_in_flight: "verification gates",
    },
    AvantFeature {
        id: "AV-62",
        name: "Hermetic Build Replay Planner",
        suite: "Build & Release",
        summary: "Computes the affected build subgraph from changed inputs and emits a deterministic topological replay order, reporting cycles and missing dependencies instead of hanging.",
        nearest_in_flight: "DAG planning",
    },
    AvantFeature {
        id: "AV-63",
        name: "Review Triage Heatmap",
        suite: "Review & Change",
        summary: "Scores changed files by churn, complexity swing, security sensitivity, and test coverage into explainable review bands, riskiest first.",
        nearest_in_flight: "review/test feedback",
    },
    AvantFeature {
        id: "AV-64",
        name: "Diff Narration Director",
        suite: "Review & Change",
        summary: "Turns structured change events into timed headline, chapter, or detail narration scripts for review, handoff, and presentation.",
        nearest_in_flight: "persistent conversations",
    },
    AvantFeature {
        id: "AV-65",
        name: "Code Archaeology Excavator",
        suite: "Living Workspace",
        summary: "Reconstructs a symbol's biography — first/last touch, active days, intent mix, dormancy gaps — from dated history events.",
        nearest_in_flight: "checkpoints",
    },
    AvantFeature {
        id: "AV-66",
        name: "Query-by-Example Edit Miner",
        suite: "Program Science",
        summary: "Generalises one before/after edit into a template and mines analogous sites, proposing the transferred edit with captures preserved.",
        nearest_in_flight: "query planning",
    },
    AvantFeature {
        id: "AV-67",
        name: "Workspace Anomaly Sentinel",
        suite: "Living Workspace",
        summary: "Flags strange days in labelled metric series with median/MAD modified z-scores — robust to the outlier it is hunting.",
        nearest_in_flight: "evaluation",
    },
    AvantFeature {
        id: "AV-68",
        name: "Capacity & Deadline Whittler",
        suite: "Capture & Focus",
        summary: "Packs whole tasks into per-day minute budgets earliest-deadline-first, reporting late and unschedulable work honestly.",
        nearest_in_flight: "DAG planning",
    },
    AvantFeature {
        id: "AV-69",
        name: "Atomic Commit Splitter",
        suite: "Files & Projects",
        summary: "Partitions tangled hunks into concern-sized commits with tests riding along and foundations landing first.",
        nearest_in_flight: "dry-run patches",
    },
    AvantFeature {
        id: "AV-70",
        name: "Refactor Portfolio Optimizer",
        suite: "Living Workspace",
        summary: "Exact knapsack selection of refactorings maximising value under cost and blast-radius budgets, with deterministic tie-breaking.",
        nearest_in_flight: "evaluation",
    },
    AvantFeature {
        id: "AV-71",
        name: "Living Glossary Miner",
        suite: "Notes & Memory",
        summary: "Mines domain terms from identifiers and prose, folds camelCase/snake/plural variants into canonical entries with contexts.",
        nearest_in_flight: "query planning",
    },
    AvantFeature {
        id: "AV-72",
        name: "Zero-Result Search Rescue",
        suite: "Help & Diagnosis",
        summary: "Repairs failed queries with ranked reformulations: stopword drops, identifier splits, singularisation, and prefix fallback.",
        nearest_in_flight: "query planning",
    },
    AvantFeature {
        id: "AV-73",
        name: "Codebase Tour Director",
        suite: "Living Workspace",
        summary: "Directs a breadth-first onboarding tour from entry roots over the dependency graph, reporting missing and unreached stops.",
        nearest_in_flight: "persistent conversations",
    },
    AvantFeature {
        id: "AV-74",
        name: "Event Rule Daemon",
        suite: "Capture & Focus",
        summary: "User-authored automation over editor events with path prefixes and per-rule cooldowns; every match is explainable.",
        nearest_in_flight: "audited/idempotent tools",
    },
    AvantFeature {
        id: "AV-75",
        name: "Selection Algebra",
        suite: "Hands, Voice & Text",
        summary: "Set operations — union, intersect, subtract, complement — over half-open character ranges for composable multi-cursor editing.",
        nearest_in_flight: "scoped permissions",
    },
    AvantFeature {
        id: "AV-76",
        name: "Pattern-by-Example Forge",
        suite: "Program Science",
        summary: "Induces a variable-width string matcher from same-length examples: literal where they agree, character classes where they vary.",
        nearest_in_flight: "adaptive sampling",
    },
    AvantFeature {
        id: "AV-77",
        name: "Incident Log Compressor",
        suite: "Help & Diagnosis",
        summary: "Compresses timestamped logs into minute-by-minute counted bursts by normalising digit runs in templates.",
        nearest_in_flight: "review/test feedback",
    },
    AvantFeature {
        id: "AV-78",
        name: "Version Matrix Solver",
        suite: "Build & Release",
        summary: "Finds the highest-rank compatible assignment of component versions covering required capabilities, by branch-and-bound.",
        nearest_in_flight: "model routing",
    },
    AvantFeature {
        id: "AV-79",
        name: "Chorded Text Engine",
        suite: "Hands, Voice & Text",
        summary: "Decodes simultaneous key chords into text with a live lift-to-emit decoder and explicit unmapped-chord reporting.",
        nearest_in_flight: "persistent conversations",
    },
    AvantFeature {
        id: "AV-80",
        name: "Transcript-to-Tasks Extractor",
        suite: "Notes & Memory",
        summary: "Classifies speaker lines into tasks, decisions, and questions while harvesting owners and due hints.",
        nearest_in_flight: "persistent conversations",
    },
    AvantFeature {
        id: "AV-81",
        name: "Agent Face Theatre",
        suite: "Living Workspace",
        summary: "Expressive animated characters for the agent and its sub-agents: faces that think, speak, work, celebrate, worry, wait for permission, and swell with pride as plans complete.",
        nearest_in_flight: "supervision ledger",
    },
    AvantFeature {
        id: "AV-82",
        name: "Paper Post Couriers",
        suite: "Living Workspace",
        summary: "The transcript as a paper trail: doc edits rendered as red/green lines on ruled sheets with margins and punched holes, user messages as paper slips, and sub-agents animating as couriers hauling envelopes from the post to the lead.",
        nearest_in_flight: "agent panel transcript",
    },
    AvantFeature {
        id: "AV-83",
        name: "Ultra Luxe Demoscene",
        suite: "Living Workspace",
        summary: "Elite demo-scene presentation for the panel: chrome-sheened text, scrolling copper bars, living plasma fields and twinkling starfields over the agent stage, paper sheets and courier route — a 32K-intro luxe view of the system.",
        nearest_in_flight: "agent panel stage",
    },
];

/// Look up a feature descriptor by `AV-NN` id.
pub fn by_id(id: &str) -> Option<&'static AvantFeature> {
    FEATURES.iter().find(|feature| feature.id == id)
}

/// Features enabled under `config` (master switch on, id not disabled).
pub fn enabled_features(config: &crate::config::AvantConfig) -> Vec<&'static AvantFeature> {
    FEATURES
        .iter()
        .filter(|feature| config.allows(feature.id))
        .collect()
}

/// JSON snapshot of the suite for status surfaces (settings summary,
/// supervision ledger, AG-UI). Pure data; rendering is the host's job.
pub fn report(config: &crate::config::AvantConfig) -> serde_json::Value {
    let enabled = enabled_features(config);
    serde_json::json!({
        "suite": "avant-garde",
        "enabled": config.enabled,
        "enabled_count": enabled.len(),
        "total_count": FEATURES.len(),
        "features": enabled.iter().map(|f| serde_json::json!({
            "id": f.id,
            "name": f.name,
            "suite": f.suite,
            "summary": f.summary,
        })).collect::<Vec<_>>(),
        "disabled_ids": config.disabled.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AvantConfig;

    #[test]
    fn exactly_eighty_three_unique_features() {
        assert_eq!(FEATURES.len(), 83);
        let mut ids: Vec<&str> = FEATURES.iter().map(|f| f.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 83);
        for (index, feature) in FEATURES.iter().enumerate() {
            assert_eq!(feature.id, format!("AV-{:02}", index + 1));
        }
    }

    #[test]
    fn lookup_and_enablement_are_consistent() {
        assert_eq!(by_id("AV-07").unwrap().name, "Interruption Thermostat");
        assert_eq!(by_id("AV-21").unwrap().name, "Paged KV Cache Allocator");
        assert_eq!(
            by_id("AV-40").unwrap().name,
            "Federated Exchange (zCDP Accountant)"
        );
        assert_eq!(by_id("AV-41").unwrap().name, "Personal Macro Deck");
        assert_eq!(by_id("AV-60").unwrap().name, "Context Link Harvester");
        assert_eq!(by_id("AV-61").unwrap().name, "API Surface Cartographer");
        assert_eq!(
            by_id("AV-80").unwrap().name,
            "Transcript-to-Tasks Extractor"
        );
        assert_eq!(by_id("AV-81").unwrap().name, "Agent Face Theatre");
        assert_eq!(by_id("AV-82").unwrap().name, "Paper Post Couriers");
        assert_eq!(by_id("AV-83").unwrap().name, "Ultra Luxe Demoscene");
        assert!(by_id("AV-84").is_none());
        let mut config = AvantConfig::default();
        assert_eq!(enabled_features(&config).len(), 83);
        config.disabled = vec!["AV-03".into(), "AV-17".into()];
        assert_eq!(enabled_features(&config).len(), 81);
        config.enabled = false;
        assert!(enabled_features(&config).is_empty());
    }

    #[test]
    fn report_counts_match_configuration() {
        let config = AvantConfig {
            disabled: vec!["AV-01".into()],
            ..AvantConfig::default()
        };
        let report = report(&config);
        assert_eq!(report["total_count"], 83);
        assert_eq!(report["enabled_count"], 82);
        assert_eq!(report["features"][0]["id"], "AV-02");
    }
}
