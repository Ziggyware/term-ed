//! Persistent, validated user preferences, with a legacy workspace fallback.
//! Secrets are referenced by environment variable name, not stored here.
#![allow(unused_imports)]
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

mod agent;
mod onnx;
mod memory;
mod ai_policy;
mod mcp_a2a;
mod ai_settings;
mod features;
mod preferences;

pub use agent::*;
pub use onnx::*;
pub use memory::*;
pub use ai_policy::*;
pub use mcp_a2a::*;
pub use ai_settings::*;
pub use features::*;
pub use preferences::*;
use ai_settings::{on_off, cap_label};
use preferences::{prepare_legacy_overlay, refresh_builtin_sub_agents, canonicalize_providers, migrate_removed_backend, migrate_providers_v5, merge};
