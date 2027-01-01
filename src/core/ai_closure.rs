//! UE round 29 (UE-561..UE-580): AI improvements only.
//! Closure wiring closing round-28 backlog plus execution/audit
//! spines: emitter registration, extraction execution, stale-plan
//! detection, mutation subprocess receipts, authority minting
//! integration, autonomy regret calibration, context seal
//! consumption, delegation drill execution, MCP snapshot handshake /
//! sampling charges / roots provenance, A2A heartbeat drift and
//! card-fetch verification, adversarial reviewer dispatch, provider
//! spend attribution, blame archaeology, exploit sandbox, profile
//! ingestion, warning burn-down feed, settings preset registry.
//! AI proposes; these machines validate, bound, price and gate.
//! Nothing auto-applies, writes or releases silently.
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
    if whole == 0 {
        0.0
    } else {
        part as f64 * 100.0 / whole as f64
    }
}

fn money(cents: u64) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

mod governance;
mod context_verification;
mod peers;
mod operations;

pub use governance::*;
pub use context_verification::*;
pub use peers::*;
pub use operations::*;
