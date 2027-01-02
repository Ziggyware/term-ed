//! Shared core: the one place both surfaces (TUI and desktop) get their
//! commands, view state and input semantics from.
//!
//! Contract (see `docs/ultra-modern-editor.md`):
//! - [`registry`] — every `Command` variant, once, with TUI + desktop
//!   entries. Adding a variant without registering it fails to compile
//!   (`command_id` is exhaustive) and fails the parity test.
//! - [`session`] — plain-data snapshot of a frame both surfaces render.
//! - [`input`] — abstract key/mouse translation into the exact
//!   `App::handle_event` calls the TUI makes.
//!
//! A feature added in `App` + `commands.rs` + registry is reachable from
//! both surfaces (palette at minimum) with only thin per-surface
//! rendering left to write.

pub mod ai_menu;
pub mod folding;
pub mod input;
pub mod multiline_completion;
pub mod palette_info;
pub mod registry;
pub mod session;
// UE round 14 flagship subsystems.
pub mod data_view;
pub mod debug;
pub mod keybindings;
pub mod macros;
pub mod perf;
pub mod scm;
pub mod splits;
pub mod test_explorer;
pub mod workspace_index;
// UE round 15 flagship subsystems.
pub mod dap_session;
pub mod diff_hunks;
pub mod http_client;
pub mod profiles;
pub mod table_query;
pub mod tasks;
pub mod theme_lab;
// UE round 16 flagship subsystems.
pub mod collab;
pub mod coverage;
pub mod debug_console;
pub mod extensions;
pub mod http_env;
pub mod notebook;
pub mod remote;
pub mod transform;
// UE-327: blocking IO off the UI thread.
pub mod jobs;
// UE round 18: AI spine, A2A roster/contracts, MCP hub, agent trace.
pub mod a2a;
pub mod agent_roster;
pub mod agent_trace;
pub mod ai_spine;
pub mod mcp_hub;
pub mod mcp_utility;
// Research-grade systems: autonomy routing, PatchProof, RepoContext,
// trajectory monitor, MCP authority lattice, run economics.
pub mod research;
// UE round 19: A2A shared memory + edit-transaction provenance.
pub mod agent_memory;
// UE round 21: AI frontier spines (RP-01..RP-10, MCP, A2A).
pub mod ai_frontier;
// UE round 22: AI orchestration spines (UE-421..UE-440).
pub mod ai_orchestration;
// UE round 23: AI synthesis spines (UE-441..UE-460).
pub mod ai_synthesis;
// UE round 24: AI assurance spines (UE-461..UE-480).
pub mod ai_assurance;
// UE round 25: AI governance spines (UE-481..UE-500).
pub mod ai_governance;
// UE round 26: AI stewardship spines (UE-501..UE-520).
pub mod ai_stewardship;
// UE round 27: AI custody/feed spines (UE-521..UE-540).
pub mod ai_custody;
// UE round 28: AI verdict spines (UE-541..UE-560).
pub mod ai_verdict;
// UE round 29: AI closure spines (UE-561..UE-580).
pub mod ai_closure;
// UE round 30: AI continuity spines (UE-581..UE-600).
pub mod ai_continuity;
// Universal Structure Decipher (Michael-ordered 2026-12-31).
pub mod ai_decipher;
pub mod ai_decipher_r40;
pub mod ai_decipher_r41;
pub mod ai_decipher_ops_r41;
pub mod ai_decipher_ops_r42;
pub mod ai_decipher_views_r41;
// UE round 31: AI sentinel spines (UE-601..UE-620).
pub mod ai_sentinel;
// UE round 32: AI horizon engines, live inputs (UE-621..UE-640).
pub mod ai_horizon;
// UE round 33: live-input adapters for MCP governance spines.
pub mod ai_live_mcp;
// UE round 34: live-input adapters for A2A delegation spines.
pub mod ai_live_a2a;
// UE round 35: live-input adapters for orchestration spines.
pub mod ai_live_orchestration;
// Feature-velocity: shared live-input spine for future ai_live_* modules.
pub mod ai_live_harness;
// UE round 36: live-input adapters for assurance/governance/stewardship spines.
pub mod ai_live_assurance;
// UE round 37: live-input adapters for research-program spines (50 items).
pub mod ai_live_r37_agent;
pub mod ai_live_r37_context;
pub mod ai_live_r37_panels;
pub mod ai_live_r37_proof;
pub mod ai_live_r37_trajectory;
pub mod ai_live_r37_verification;
// UE round 38: live-input adapters for verdict/closure spines UE-541..591 (50 items).
pub mod ai_live_r38_agent;
pub mod ai_live_r38_context;
pub mod ai_live_r38_governance;
pub mod ai_live_r38_mcp;
pub mod ai_live_r38_proof;
// UE round 39: live-input adapters (50 incomplete items).
pub mod ai_live_r39_agent;
pub mod ai_live_r39_assurance;
pub mod ai_live_r39_continuity;
pub mod ai_live_r39_custody;
pub mod ai_live_r39_mcp;
pub mod ai_live_r39_sentinel;
// UE round 40: live-input governance adapters + decipher/collab/timeline cores.
pub mod ai_live_r40_governance;
pub mod collab_socket;
pub mod job_stamps;
pub mod timeline_lineage;
pub mod edit_transactions;
