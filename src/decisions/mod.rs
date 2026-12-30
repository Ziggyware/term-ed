//! Typed decision engine for term-ed.
//!
//! Provides structured probabilistic decisions (`noul`, `choice`, `score`)
//! replacing brittle LLM prompt parsing. Includes a local offline heuristic
//! backend, a TypeSafe Jev HTTP backend, and a replay cassette backend.

pub mod cassette;
pub mod engine;
pub mod heuristic;
pub mod jev;
pub mod policy;
pub mod types;

pub use cassette::CassetteBackend;
pub use engine::DecisionEngine;
pub use heuristic::LocalHeuristicBackend;
pub use jev::JevHttpBackend;
pub use policy::{ModelSelector, PermissionPolicy, PermissionVerdict};
pub use types::{ChoiceResult, DecisionContext, NoulResult, ScoreResult};

use std::sync::{Arc, Mutex, OnceLock};

/// Default decision engine instance based on environment configuration.
/// Defaults to LocalHeuristicBackend (zero config, free, offline).
/// Uses JevHttpBackend if `TERMED_JEV_API_KEY` is set.
///
/// Process-wide singleton: both backends are stateless after construction
/// (the heuristic backend's fields are three immutable `Vec<Regex>` read
/// only through `&self`; the Jev backend's fields are immutable strings,
/// a pooled HTTP agent, and that same heuristic fallback), and
/// `DecisionEngine` requires `Send + Sync` — so one instance is safely
/// shared by every worker instead of recompiling the regex set (and, for
/// Jev, rebuilding the HTTP agent) per worker. The environment is read
/// once, on first use.
pub fn default_engine() -> Arc<dyn DecisionEngine> {
    engine_for("")
}

/// Decision engine honoring the persisted `agent.jev_url`. The API key
/// stays environment-only (`TERMED_JEV_API_KEY`); `TERMED_JEV_URL`
/// overrides the configured endpoint. Engines are cached per resolved
/// URL so workers do not recompile the heuristic regex set (or rebuild
/// the HTTP agent) on every spawn.
pub fn engine_for(configured_url: &str) -> Arc<dyn DecisionEngine> {
    type EngineCache = Mutex<Vec<(String, Arc<dyn DecisionEngine>)>>;
    static CACHE: OnceLock<EngineCache> = OnceLock::new();
    let key = std::env::var("TERMED_JEV_API_KEY")
        .ok()
        .filter(|k| !k.trim().is_empty());
    let url = match &key {
        Some(_) => std::env::var("TERMED_JEV_URL")
            .ok()
            .filter(|u| !u.trim().is_empty())
            .unwrap_or_else(|| {
                if configured_url.trim().is_empty() {
                    "https://api.typesafe.ai/v1".into()
                } else {
                    configured_url.trim().to_string()
                }
            }),
        None => String::new(),
    };
    let cache = CACHE.get_or_init(|| Mutex::new(Vec::new()));
    let mut cache = cache.lock().expect("decision engine cache poisoned");
    if let Some((_, engine)) = cache.iter().find(|(u, _)| *u == url) {
        return engine.clone();
    }
    let engine: Arc<dyn DecisionEngine> = match key {
        Some(key) => Arc::new(JevHttpBackend::new(url.clone(), key)),
        None => Arc::new(LocalHeuristicBackend::new()),
    };
    cache.push((url, engine.clone()));
    engine
}
