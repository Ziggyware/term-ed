//! Research-grade agentic systems (Michael's research map, 2026-12-31):
//! least autonomy necessary, compiled context, execution-grounded
//! verification, limited authority, cost per accepted result.
//!
//! RP-01 AutonomyRouter, RP-02 RepoContext claims, RP-03 PatchProof,
//! RP-05 TrajectoryMonitor, RP-06 MCP Authority Lattice, evaluation
//! metrics. Pure shared-core logic; surfaces render, agents consume.
#![allow(unused_imports)]

use std::collections::HashMap;

mod autonomy;
mod repo_context;
mod patchproof;
mod trajectory;
mod authority;
mod economics;
mod parsers;

pub use autonomy::*;
pub use repo_context::*;
pub use patchproof::*;
pub use trajectory::*;
pub use authority::*;
pub use economics::*;
pub use parsers::*;
use autonomy::{record_regret};
use repo_context::{claim_subject, sweep_claims};
use patchproof::{remediation_action};
use authority::{authority_token_matches, authority_hit, classify_routine};
