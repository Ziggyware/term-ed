//! UE round 27 (UE-521..UE-540): AI improvements only.
//! Custody/feed spines closing round-26 backlog: turn-outcome feed,
//! architecture edges, doc claims, approval capture writer, caller
//! extraction, mutation runner feed, context refresh, authority
//! receipts, MCP elicitation/cache/capability-drift, A2A heartbeats/
//! escrow, memory conflicts, checkpoint replay, test selection,
//! dependency migration verification, provider failover, warning
//! feed, legacy settings. AI proposes; these machines validate,
//! bound, price and gate. Nothing auto-applies or writes silently.
#![allow(unused_imports)]

use std::collections::{BTreeMap, BTreeSet};

fn fnv1a(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn pct(part: u64, whole: u64) -> f64 {
    if whole == 0 { 0.0 } else { part as f64 * 100.0 / whole as f64 }
}

fn money(cents: u64) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

mod ingestion;
mod verification_mcp;
mod delegation_state;
mod operations;

pub use ingestion::*;
pub use verification_mcp::*;
pub use delegation_state::*;
pub use operations::*;
use verification_mcp::{authority_receipt_hash, scope_covers, secret_looking, cache_bytes};
use delegation_state::{ue531_rank, ue531_tool_map, ue533_keys, ue534_score};
