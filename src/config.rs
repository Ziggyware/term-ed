//! Persistent, validated user preferences, with a legacy workspace fallback.
//! Secrets are referenced by environment variable name, not stored here.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandPolicy {
    #[default]
    Ask,
    Deny,
    RiskAssessed,
    /// Never ask: run every command the risk policy does not block. Chosen
    /// with **Never ask** on a permission card or in the agent settings.
    Allow,
}

impl CommandPolicy {
    /// How much freedom a policy grants, used to keep a delegated agent from
    /// widening the permissions of the agent that delegated to it.
    pub fn rank(self) -> u8 {
        match self {
            CommandPolicy::Deny => 0,
            CommandPolicy::Ask => 1,
            CommandPolicy::RiskAssessed => 2,
            CommandPolicy::Allow => 3,
        }
    }

    /// The stricter of two policies.
    pub fn intersect(self, other: Self) -> Self {
        if self.rank() <= other.rank() {
            self
        } else {
            other
        }
    }
}

/// An active on-device ONNX inference session: the server base URL and the
/// model id it advertised.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalInference {
    pub endpoint: String,
    pub model: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentConfig {
    /// auto, builtin, custom, or the display name of a detected ACP agent.
    pub backend: String,
    pub command: String,
    /// Empty strings preserve the environment / provider default.
    pub model: String,
    /// The built-in provider: `local` (default, on-device ONNX inference)
    /// or `custom` (the user's own OpenAI-compatible endpoint). `onnx` is
    /// an alias for `local`; `auto` means inherit (sub-agent profiles) and
    /// resolves to the parent's provider, or local for the primary agent.
    /// Never contains a key.
    pub provider: String,
    /// Base URL for the `custom` provider. Ignored by local inference.
    pub endpoint: String,
    /// Base URL of the local ONNX inference server. Empty uses the loopback
    /// default (`http://127.0.0.1:8080/v1`).
    pub local_endpoint: String,
    pub api_key_env: String,
    pub instructions: String,
    /// Runtime-only ancestor rules; never accepted from workspace JSON.
    #[serde(skip)]
    pub inherited_instructions: Vec<String>,
    pub max_steps: usize,
    pub read_only: bool,
    pub commands: CommandPolicy,
    pub plugins: bool,
    /// Empty = all enabled plugins. Execution still needs approval every time.
    pub allowed_plugins: Vec<String>,
    pub denied_plugins: Vec<String>,
    /// Skills attached to every prompt. Other enabled skills can be read on demand.
    pub skills: Vec<String>,
    pub sub_agents: bool,
    pub max_delegations: usize,
    pub task_timeout_secs: u64,
    pub max_agent_depth: usize,
    pub max_concurrent_tasks: usize,
    pub stall_timeout_secs: u64,
    pub generated_tools: bool,
    pub max_output_tokens: usize,
    pub auto_context: bool,
    /// Encoder model for semantic search. Empty means the built-in default;
    /// a Hugging Face repo id or a local directory both work.
    pub embedding_model: String,
    /// Shell program + leading arguments for agent shell commands, e.g.
    /// `bash -c`. Empty = detect. `TERMED_SHELL` overrides at runtime.
    pub shell_command: String,
    /// Python interpreter for the local ONNX server. Empty = `python3`
    /// (`python` on Windows). `TERMED_PYTHON` overrides at runtime.
    pub python_command: String,
    /// Jev decision-service endpoint. Empty = the default service URL.
    /// The API key itself is never stored here: `TERMED_JEV_API_KEY`
    /// (environment only) enables the cloud backend, and
    /// `TERMED_JEV_URL` overrides this endpoint at runtime.
    pub jev_url: String,
    /// Shell commands scoring below this risk (0–1) run without asking.
    /// 0 = always ask. `TERMED_AUTO_ALLOW=0` forces 0 at runtime.
    pub auto_allow_threshold: f32,
    /// Shell commands scoring at or above this risk (0–1) are blocked.
    pub block_threshold: f32,
    /// ONNX Runtime operation: execution providers, threading, graph
    /// optimization, precision/variant selection, caches and sampling.
    pub onnx: OnnxConfig,
    /// Document embeddings index and hybrid retrieval behaviour.
    pub retrieval: RetrievalConfig,
    /// Research-grade AI policy: autonomy routing, verification
    /// portfolio, budgets, trajectory monitoring, context budget,
    /// MCP authority/sampling and A2A contract defaults. Presets are
    /// the primary UI; raw knobs stay editable underneath. Absent in
    /// older settings files (serde default), so they parse unchanged.
    #[serde(default)]
    pub ai: AiConfig,
}

/// How the local ONNX Runtime sessions are built and run. Every field maps
/// to a real runtime knob in the embedded server; defaults are the
/// research-grade fast path (best available execution provider, all graph
/// optimizations, optimized-graph + EP-context caches, prefix KV cache).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OnnxConfig {
    /// High-level runtime mode (preset): `balanced` (default),
    /// `max-performance`, `low-latency`, `low-memory`, `battery-saver`,
    /// `deterministic`, `cpu-only`, `gpu`, or `custom`. Selecting a
    /// preset rewrites the knobs below to that mode's mapping; editing
    /// any knob by hand flips this to `custom`. The knobs remain the
    /// source of truth the server consumes — the preset is the label
    /// for the mode they currently spell. Config files written before
    /// presets existed have no such field: they load with their exact
    /// knob values and are labelled `custom` unless the knobs already
    /// match a preset exactly (see `reconcile_preset`).
    pub preset: String,
    /// Execution providers in preference order, e.g. `["cuda", "cpu"]` or
    /// `["directml", "cpu"]`. Empty = auto chain (CUDA, DirectML, CoreML,
    /// ROCm/MIGraphX, OpenVINO, QNN, XNNPACK, CPU — whichever the installed
    /// ONNX Runtime actually provides, with per-provider fallback).
    pub execution_providers: Vec<String>,
    /// GPU/NPU device index for providers that take one. Empty = provider default.
    pub device_id: Option<i32>,
    /// Intra-op threads. 0 = physical core count (SMT siblings mostly waste
    /// power in decode); the editor and embedding session share the machine.
    pub intra_threads: usize,
    /// Inter-op threads for parallel graph execution. 0 = runtime default.
    pub inter_threads: usize,
    /// `all` | `extended` | `basic` | `disabled` graph optimization level.
    pub graph_optimization: String,
    /// Weight variant policy: `auto` picks by execution provider (GPU:
    /// q4f16/fp16, CPU: int8/q8), or pin `q4` | `q4f16` | `int8` | `q8` |
    /// `fp16` | `fp32`. Only the chosen variant is downloaded.
    pub precision: String,
    /// Cache the optimized graph on disk so later loads skip optimization.
    pub optimized_cache: bool,
    /// Cache compiled execution-provider context (DirectML/OpenVINO/QNN…)
    /// on disk so later loads skip kernel compilation.
    pub ep_context_cache: bool,
    /// Let intra/inter-op thread pools spin briefly for work (lower latency,
    /// more idle CPU). `spin_duration_us` bounds the spin window when > 0.
    pub allow_spinning: bool,
    pub spin_duration_us: u64,
    /// Intra-op thread affinities, e.g. `"1,2;3,4"`. Empty = runtime default.
    pub thread_affinity: String,
    /// Memory-pattern optimization (plan allocations from a warmup shape).
    pub memory_pattern: bool,
    /// CPU memory arena (BFC allocator) for activation buffers.
    pub cpu_arena: bool,
    /// Flush denormal floats to zero in CPU kernels.
    pub denormal_as_zero: bool,
    /// Prepack constant weights into kernel-friendly layouts at load.
    pub prepacking: bool,
    /// Deterministic compute (reproducible, usually slower).
    pub deterministic: bool,
    /// Profiling output path prefix. Empty = profiling off.
    pub profiling: String,
    /// Run a tiny warmup inference after load so lazy allocation and kernel
    /// selection do not land on the first real token.
    pub warmup: bool,
    /// Prompt+output token budget enforced before generation. 0 = model max.
    pub context_length: usize,
    /// Prefill chunk size in tokens (bounds activation memory and keeps
    /// time-to-first-token smooth on long prompts). 0 = single prefill.
    pub chunked_prefill_tokens: usize,
    /// Reuse KV cache for shared prompt prefixes across turns (the agent
    /// system prompt + history), LRU-bounded by entries and megabytes.
    pub prefix_cache: bool,
    pub prefix_cache_entries: usize,
    pub prefix_cache_mb: usize,
    /// Sampling defaults for local generation.
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: usize,
    pub min_p: f32,
    pub repetition_penalty: f32,
    pub frequency_penalty: f32,
    pub presence_penalty: f32,
    /// Fixed sampling seed for reproducible output. Empty = random.
    pub seed: Option<u64>,
    /// Optional draft model (repo id or local directory) for speculative
    /// decoding: the draft proposes, the main model verifies exactly.
    pub draft_model: String,
    /// Tokens proposed per speculative step.
    pub speculative_tokens: usize,
    /// Embedding pooling: `auto` (per-model preset) | `mean` | `cls` | `last`.
    pub embedding_pooling: String,
    /// Instruction prefixes for asymmetric retrieval. Empty = per-model
    /// preset; set to a single space to force no prefix.
    pub embedding_query_prefix: Option<String>,
    pub embedding_passage_prefix: Option<String>,
    /// Matryoshka truncation: keep this many leading dimensions (then
    /// renormalize). 0 = full width.
    pub embedding_dimensions: usize,
    /// Token budget per embedding batch (length-sorted to minimize padding).
    pub embedding_batch_tokens: usize,
    /// Encoder truncation length in tokens.
    pub embedding_max_length: usize,
    /// Optional cross-encoder model for reranking retrieval candidates.
    /// Empty = no reranker (no extra download).
    pub rerank_model: String,
    /// Memory-system optimizations for weights, index and IPC. Safe hacks
    /// run by default; privilege-requiring ones stay off until
    /// `memory.admin_opt_in` is set (see [`MemoryHacksConfig`]).
    #[serde(default)]
    pub memory: MemoryHacksConfig,
}

/// Memory hacks for the local ONNX server: page locking, large pages,
/// memory-mapped weights, shared-memory IPC, core pinning, priority and
/// timer tuning, NUMA placement, pinned GPU buffers, prefetching and
/// index/cache protection.
///
/// Gating semantics: `admin_opt_in` is the master gate for the
/// privilege-requiring hacks (locking pages, large pages, priority
/// boost). Those run only when it is `true` *and* the one-time OS grant
/// they need is in place; without either, the server skips them and
/// loads normally. The safe hacks (mmap, shared-memory IPC, pinning
/// where the OS permits, NUMA, pinned buffers, prefetch, protection)
/// run by default with no opt-in. Every hack can be disabled
/// individually, a hack that fails degrades to the plain path instead
/// of blocking the load, and the server reports per-hack status in the
/// `memory_hacks` object of its `/healthz` body.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryHacksConfig {
    /// Master opt-in for privilege-requiring hacks (lock pages, large
    /// pages, priority boost). Default off: they also need a one-time OS
    /// grant (e.g. the lock-pages privilege / raised memlock limit), so
    /// they never engage silently. Safe hacks ignore this flag.
    pub admin_opt_in: bool,
    /// Lock weight pages in RAM so they are never paged out.
    /// Privilege-requiring: needs `admin_opt_in` plus the OS grant.
    pub lock_weights: bool,
    /// Back weights with large (2 MiB) pages to cut TLB misses.
    /// Privilege-requiring: needs `admin_opt_in` plus the OS grant.
    pub large_pages: bool,
    /// Memory-map weight files instead of reading them into heap copies,
    /// so the OS page cache is the single shared copy. Safe: on by
    /// default, no opt-in needed.
    pub mmap_weights: bool,
    /// Share weights/index with the editor and embedding session through
    /// shared memory instead of per-process copies. Safe: on by default,
    /// falls back to copies when shared memory is unavailable.
    pub shared_memory_ipc: bool,
    /// Pin inference threads to performance cores on hybrid CPUs, where
    /// the OS permits affinity without extra privilege. Safe: on by
    /// default, silently skipped where unsupported.
    pub p_core_pinning: bool,
    /// Raise server process/thread scheduling priority so decode is not
    /// preempted by background work. Privilege-requiring: needs
    /// `admin_opt_in` plus the OS grant.
    pub priority_boost: bool,
    /// Requested OS timer resolution in milliseconds (1 = finest usual
    /// setting, 0 = leave the OS default). Capped at 15, the coarsest
    /// common default. Safe: on by default where supported.
    pub timer_resolution_ms: u32,
    /// Place weights and thread pools on the NUMA node that runs them.
    /// Safe: on by default, a no-op on single-node machines.
    pub numa_aware: bool,
    /// Page-locked host buffers for GPU transfers (faster, truly async
    /// copies). Safe: on by default, falls back to pageable buffers.
    pub gpu_pinned_memory: bool,
    /// Prefetch/pre-fault weight and index pages at load so first-token
    /// latency does not pay page-in costs. Safe: on by default.
    pub prefetch: bool,
    /// Mark the loaded index/cache pages read-only/protected where the
    /// OS supports it, so stray writes fault instead of corrupting.
    /// Safe: on by default, skipped where unsupported.
    pub protect_index_and_cache: bool,
    /// Cap on locked memory in MiB when `lock_weights` engages.
    /// 0 = the server chooses its default bound from the loaded weights
    /// and index. Sanity-capped at 1 TiB by validation.
    pub max_locked_mb: u64,
}

impl Default for MemoryHacksConfig {
    fn default() -> Self {
        Self {
            admin_opt_in: false,
            lock_weights: true,
            large_pages: true,
            mmap_weights: true,
            shared_memory_ipc: true,
            p_core_pinning: true,
            priority_boost: true,
            timer_resolution_ms: 1,
            numa_aware: true,
            gpu_pinned_memory: true,
            prefetch: true,
            protect_index_and_cache: true,
            max_locked_mb: 0,
        }
    }
}

impl Default for OnnxConfig {
    fn default() -> Self {
        Self {
            preset: "balanced".into(),
            execution_providers: Vec::new(),
            device_id: None,
            intra_threads: 0,
            inter_threads: 0,
            graph_optimization: "all".into(),
            precision: "auto".into(),
            optimized_cache: true,
            ep_context_cache: true,
            allow_spinning: true,
            spin_duration_us: 0,
            thread_affinity: String::new(),
            memory_pattern: true,
            cpu_arena: true,
            denormal_as_zero: true,
            prepacking: true,
            deterministic: false,
            profiling: String::new(),
            warmup: true,
            context_length: 8192,
            chunked_prefill_tokens: 512,
            prefix_cache: true,
            prefix_cache_entries: 8,
            prefix_cache_mb: 256,
            temperature: 0.2,
            top_p: 0.9,
            top_k: 40,
            min_p: 0.05,
            repetition_penalty: 1.1,
            frequency_penalty: 0.0,
            presence_penalty: 0.0,
            seed: None,
            draft_model: String::new(),
            speculative_tokens: 4,
            embedding_pooling: "auto".into(),
            embedding_query_prefix: None,
            embedding_passage_prefix: None,
            embedding_dimensions: 0,
            embedding_batch_tokens: 8192,
            embedding_max_length: 512,
            rerank_model: String::new(),
            memory: MemoryHacksConfig::default(),
        }
    }
}

impl OnnxConfig {
    /// Every runtime mode, in settings-dropdown order. `custom` is not
    /// a mapping: it means "the knobs as they currently stand".
    pub const PRESETS: &[(&str, &str)] = &[
        (
            "balanced",
            "Research-grade defaults: best provider, all optimizations, caches and prefix KV cache on",
        ),
        (
            "max-performance",
            "Everything on: large prefix cache, warmup, prepacking, safe memory hacks; admin opt-in untouched",
        ),
        (
            "low-latency",
            "Fastest first token: thread spinning, small prefill chunks, warmup, prefix cache",
        ),
        (
            "low-memory",
            "Small footprint: int8 weights, no prefix cache or arena, bounded context and embedding batches",
        ),
        (
            "battery-saver",
            "Quiet and cool: no spinning, 2 threads, no warmup, smaller context and caches",
        ),
        (
            "deterministic",
            "Reproducible output: deterministic compute, temperature 0, fixed seed, no speculative decoding",
        ),
        (
            "cpu-only",
            "Never touch a GPU/NPU: CPU provider with int8 weights",
        ),
        (
            "gpu",
            "Prefer the GPU: CUDA/DirectML/CoreML chain with q4f16 weights",
        ),
        ("custom", "The advanced knobs below, exactly as set by hand"),
    ];

    pub fn is_preset(name: &str) -> bool {
        Self::PRESETS.iter().any(|(preset, _)| *preset == name)
    }

    /// The complete knob mapping for a preset, built from the balanced
    /// defaults plus that mode's overrides. User-specific fields a mode
    /// has no opinion about are preserved from `self`: device index,
    /// thread affinity, profiling path, draft/rerank models, embedding
    /// pooling/prefixes/dimensions, sampling seed (except deterministic
    /// fills one in), and the memory-hack admin opt-in + locked cap —
    /// a preset never enables privilege hacks. `custom` and unknown
    /// names return `None` (no mapping to apply).
    pub fn preset_config(&self, name: &str) -> Option<Self> {
        if name == "custom" || !Self::is_preset(name) {
            return None;
        }
        let mut cfg = Self {
            preset: name.into(),
            device_id: self.device_id,
            thread_affinity: self.thread_affinity.clone(),
            profiling: self.profiling.clone(),
            seed: self.seed,
            draft_model: self.draft_model.clone(),
            embedding_pooling: self.embedding_pooling.clone(),
            embedding_query_prefix: self.embedding_query_prefix.clone(),
            embedding_passage_prefix: self.embedding_passage_prefix.clone(),
            embedding_dimensions: self.embedding_dimensions,
            rerank_model: self.rerank_model.clone(),
            memory: MemoryHacksConfig {
                admin_opt_in: self.memory.admin_opt_in,
                max_locked_mb: self.memory.max_locked_mb,
                ..MemoryHacksConfig::default()
            },
            ..Self::default()
        };
        match name {
            "balanced" => {}
            "max-performance" => {
                cfg.context_length = 16_384;
                cfg.chunked_prefill_tokens = 1024;
                cfg.prefix_cache_entries = 32;
                cfg.prefix_cache_mb = 1024;
                cfg.speculative_tokens = 8;
                cfg.embedding_batch_tokens = 16_384;
            }
            "low-latency" => {
                cfg.spin_duration_us = 2000;
                cfg.chunked_prefill_tokens = 128;
                cfg.prefix_cache_entries = 16;
                cfg.prefix_cache_mb = 512;
                cfg.speculative_tokens = 6;
                cfg.inter_threads = 1;
            }
            "low-memory" => {
                cfg.precision = "int8".into();
                cfg.optimized_cache = false;
                cfg.ep_context_cache = false;
                cfg.allow_spinning = false;
                cfg.memory_pattern = false;
                cfg.cpu_arena = false;
                cfg.prepacking = false;
                cfg.context_length = 4096;
                cfg.chunked_prefill_tokens = 128;
                cfg.prefix_cache = false;
                cfg.prefix_cache_entries = 0;
                cfg.prefix_cache_mb = 0;
                cfg.speculative_tokens = 0;
                cfg.embedding_batch_tokens = 1024;
                cfg.embedding_max_length = 256;
                cfg.memory.gpu_pinned_memory = false;
                cfg.memory.prefetch = false;
                cfg.memory.timer_resolution_ms = 0;
            }
            "battery-saver" => {
                cfg.precision = "int8".into();
                cfg.intra_threads = 2;
                cfg.inter_threads = 1;
                cfg.graph_optimization = "extended".into();
                cfg.allow_spinning = false;
                cfg.warmup = false;
                cfg.context_length = 4096;
                cfg.chunked_prefill_tokens = 256;
                cfg.prefix_cache_entries = 4;
                cfg.prefix_cache_mb = 64;
                cfg.speculative_tokens = 0;
                cfg.embedding_batch_tokens = 2048;
                cfg.memory.p_core_pinning = false;
                cfg.memory.priority_boost = false;
                cfg.memory.prefetch = false;
                cfg.memory.timer_resolution_ms = 0;
            }
            "deterministic" => {
                cfg.deterministic = true;
                cfg.allow_spinning = false;
                cfg.temperature = 0.0;
                cfg.top_p = 1.0;
                cfg.top_k = 0;
                cfg.min_p = 0.0;
                cfg.repetition_penalty = 1.0;
                cfg.frequency_penalty = 0.0;
                cfg.presence_penalty = 0.0;
                if cfg.seed.is_none() {
                    cfg.seed = Some(42);
                }
                cfg.speculative_tokens = 0;
            }
            "cpu-only" => {
                cfg.execution_providers = vec!["cpu".into()];
                cfg.precision = "int8".into();
                cfg.memory.gpu_pinned_memory = false;
            }
            "gpu" => {
                cfg.execution_providers = vec![
                    "cuda".into(),
                    "directml".into(),
                    "coreml".into(),
                    "cpu".into(),
                ];
                cfg.precision = "q4f16".into();
                cfg.prefix_cache_entries = 16;
                cfg.prefix_cache_mb = 512;
            }
            _ => return None,
        }
        Some(cfg)
    }

    /// Apply a runtime mode: rewrite the knobs to its mapping.
    /// Idempotent; `custom` only relabels, knobs untouched. The whole
    /// config (preset included) feeds the server config hash, so a
    /// mode change restarts/reconfigures the local server exactly like
    /// a knob change.
    pub fn apply_preset(&mut self, name: &str) -> Result<()> {
        let name = name.trim().to_ascii_lowercase();
        if !Self::is_preset(&name) {
            bail!(
                "Unknown ONNX runtime mode {name:?}; choose one of: {}",
                Self::PRESETS
                    .iter()
                    .map(|(preset, _)| *preset)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if let Some(cfg) = self.preset_config(&name) {
            *self = cfg;
        } else {
            self.preset = name;
        }
        Ok(())
    }

    /// True when the knobs exactly spell the named preset's mapping.
    pub fn matches_preset(&self, name: &str) -> bool {
        self.preset_config(name).is_some_and(|cfg| cfg == *self)
    }

    /// Honest labelling after load / hand edits: a non-custom preset
    /// whose knobs no longer match its mapping becomes `custom`.
    /// Knob values are never changed here, so existing config files
    /// keep identical effective behavior.
    pub fn reconcile_preset(&mut self) {
        self.preset = self.preset.trim().to_ascii_lowercase();
        // Unknown names are left alone so validate() can reject them by
        // name instead of silently relabelling them custom.
        if Self::is_preset(&self.preset)
            && self.preset != "custom"
            && !self.matches_preset(&self.preset.clone())
        {
            self.preset = "custom".into();
        }
    }

    pub fn validate(&self) -> Result<()> {
        if !Self::is_preset(&self.preset) {
            bail!(
                "ONNX preset must be one of: {}",
                Self::PRESETS
                    .iter()
                    .map(|(preset, _)| *preset)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if !matches!(
            self.graph_optimization.as_str(),
            "all" | "extended" | "basic" | "disabled"
        ) {
            bail!("ONNX graph_optimization must be all, extended, basic or disabled");
        }
        if !matches!(
            self.precision.as_str(),
            "auto" | "q4" | "q4f16" | "int8" | "q8" | "fp16" | "fp32"
        ) {
            bail!("ONNX precision must be auto, q4, q4f16, int8, q8, fp16 or fp32");
        }
        if !matches!(
            self.embedding_pooling.as_str(),
            "auto" | "mean" | "cls" | "last"
        ) {
            bail!("ONNX embedding_pooling must be auto, mean, cls or last");
        }
        if self.intra_threads > 256 || self.inter_threads > 256 {
            bail!("ONNX thread counts must be at most 256 (0 = auto)");
        }
        if self.context_length != 0 && !(256..=1_048_576).contains(&self.context_length) {
            bail!("ONNX context_length must be 0 (model max) or 256–1048576");
        }
        if self.chunked_prefill_tokens > 65_536 {
            bail!("ONNX chunked_prefill_tokens must be at most 65536 (0 = off)");
        }
        if self.prefix_cache_entries > 1024 || self.prefix_cache_mb > 65_536 {
            bail!("ONNX prefix cache bounds are too large");
        }
        if !(0.0..=2.0).contains(&self.temperature)
            || !(0.0..=1.0).contains(&self.top_p)
            || !(0.0..=1.0).contains(&self.min_p)
            || !(0.5..=2.0).contains(&self.repetition_penalty)
            || !(-2.0..=2.0).contains(&self.frequency_penalty)
            || !(-2.0..=2.0).contains(&self.presence_penalty)
        {
            bail!(
                "ONNX sampling values out of range (temperature 0–2, top_p/min_p 0–1, penalties bounded)"
            );
        }
        if self.top_k > 100_000 || self.speculative_tokens > 32 {
            bail!("ONNX top_k/speculative_tokens too large");
        }
        if self.embedding_dimensions > 8192
            || !(128..=1_048_576).contains(&self.embedding_batch_tokens)
            || !(16..=8192).contains(&self.embedding_max_length)
        {
            bail!("ONNX embedding dimensions/batch/max-length out of range");
        }
        if self.memory.timer_resolution_ms > 15 {
            bail!(
                "ONNX memory.timer_resolution_ms must be at most 15 (0 = OS default, 1 = finest)"
            );
        }
        if self.memory.max_locked_mb > 1_048_576 {
            bail!(
                "ONNX memory.max_locked_mb must be at most 1048576 MiB (1 TiB; 0 = server-chosen bound)"
            );
        }
        for ep in &self.execution_providers {
            if ep.trim().is_empty() || ep.len() > 64 {
                bail!("ONNX execution provider names must be short and nonempty");
            }
        }
        Ok(())
    }
}

/// Document embeddings index + hybrid retrieval behaviour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RetrievalConfig {
    /// Fuse BM25 lexical ranking with dense vectors (reciprocal rank fusion).
    /// Exact-identifier recall is where pure vector search fails on code.
    pub hybrid: bool,
    /// Maximal-marginal-relevance lambda: 1 = pure relevance, 0 = pure diversity.
    pub mmr_lambda: f32,
    /// Persist the index (content-hash keyed, int8-quantized vectors) in the
    /// user config directory so re-indexing only embeds what changed.
    pub persist_index: bool,
    /// Chunk budget in bytes before a chunk is split at a line boundary.
    pub chunk_bytes: usize,
    /// Lines of overlap carried into the next chunk for context continuity.
    pub chunk_overlap_lines: usize,
    /// Minimum dense cosine score for a hit to count as related.
    pub min_score: f32,
    /// Cap hits per file so one file cannot flood the result list.
    pub max_hits_per_file: usize,
    /// Inject retrieved workspace context into agent prompts automatically.
    pub agent_context: bool,
    /// Byte budget for retrieved context injected per turn.
    pub agent_context_bytes: usize,
}

impl Default for RetrievalConfig {
    fn default() -> Self {
        Self {
            hybrid: true,
            mmr_lambda: 0.7,
            persist_index: true,
            chunk_bytes: 1200,
            chunk_overlap_lines: 2,
            min_score: 0.25,
            max_hits_per_file: 4,
            agent_context: true,
            agent_context_bytes: 12_288,
        }
    }
}

impl RetrievalConfig {
    pub fn validate(&self) -> Result<()> {
        if !(0.0..=1.0).contains(&self.mmr_lambda) || !(-1.0..=1.0).contains(&self.min_score) {
            bail!("Retrieval mmr_lambda must be 0–1 and min_score -1–1");
        }
        if !(128..=65_536).contains(&self.chunk_bytes) || self.chunk_overlap_lines > 64 {
            bail!("Retrieval chunk_bytes must be 128–65536 and overlap at most 64 lines");
        }
        if self.max_hits_per_file > 1000 || self.agent_context_bytes > 1_048_576 {
            bail!("Retrieval hit/context bounds are too large");
        }
        Ok(())
    }
}

// ---------- AI policy: autonomy / verification / budgets / MCP / A2A ----------
//
// Task-oriented presets over raw knobs (same pattern as OnnxConfig):
// selecting a preset rewrites the knobs it governs; editing a knob by
// hand flips the preset label to `custom`. The knobs are the source of
// truth consumers read. Every type here is plain config + pure policy
// functions over the shared cores (`core::research`, `core::mcp_hub`,
// `core::agent_roster`) so both surfaces and the agent consume one
// definition. Consumption sites that live outside this file are named
// on each method.

/// How much autonomy a task may use. `LeastNecessary` is the research
/// default: `core::research::route_autonomy` picks the cheapest
/// sufficient level per task. The fixed modes cap or floor that
/// decision. Consumption: agent turn start (builtin_agent) calls
/// [`AutonomyConfig::route`]; until wired there, the mode is shown in
/// both panels and enforced for delegated configs via `narrowed_by`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyMode {
    #[default]
    LeastNecessary,
    /// Never above the agentless pipeline, whatever the router says.
    AgentlessFirst,
    /// Always a single tool-using agent (no multi-trajectory fan-out).
    SingleAgent,
    /// Always independent trajectories + verifier (most expensive).
    MultiTrajectory,
}

impl AutonomyMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::LeastNecessary => "least necessary (router)",
            Self::AgentlessFirst => "agentless first (cap)",
            Self::SingleAgent => "single agent",
            Self::MultiTrajectory => "multi-trajectory + verifier",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::LeastNecessary => Self::AgentlessFirst,
            Self::AgentlessFirst => Self::SingleAgent,
            Self::SingleAgent => Self::MultiTrajectory,
            Self::MultiTrajectory => Self::LeastNecessary,
        }
    }
    /// Widest autonomy this mode permits, for delegation narrowing.
    fn cap(self) -> crate::core::research::AutonomyLevel {
        use crate::core::research::AutonomyLevel as L;
        match self {
            Self::AgentlessFirst => L::Agentless,
            Self::SingleAgent => L::SingleAgent,
            Self::LeastNecessary | Self::MultiTrajectory => L::MultiTrajectory,
        }
    }
}

/// Task-oriented autonomy preset: one choice sets routing mode plus
/// trajectory strictness. `Custom` = knobs edited by hand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyPreset {
    /// Agentless cap, tight trajectory monitor: cheap, supervised.
    Cautious,
    #[default]
    Balanced,
    /// Router floor of a single agent, loose monitor: exploration.
    Autonomous,
    Custom,
}

impl AutonomyPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cautious => "cautious",
            Self::Balanced => "balanced",
            Self::Autonomous => "autonomous",
            Self::Custom => "custom",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Cautious => Self::Balanced,
            Self::Balanced => Self::Autonomous,
            Self::Autonomous => Self::Cautious,
            Self::Custom => Self::Balanced,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutonomyConfig {
    pub preset: AutonomyPreset,
    pub mode: AutonomyMode,
}

impl Default for AutonomyConfig {
    fn default() -> Self {
        Self {
            preset: AutonomyPreset::Balanced,
            mode: AutonomyMode::LeastNecessary,
        }
    }
}

impl AutonomyConfig {
    /// Route one task: the research router decides, the mode caps or
    /// floors it. Pure; the agent host calls this at turn start.
    pub fn route(
        &self,
        features: &crate::core::research::TaskFeatures,
    ) -> crate::core::research::AutonomyDecision {
        use crate::core::research::AutonomyLevel as L;
        let mut decision = crate::core::research::route_autonomy(features);
        match self.mode {
            AutonomyMode::LeastNecessary => {}
            AutonomyMode::AgentlessFirst if decision.level > L::Agentless => {
                decision.level = L::Agentless;
                decision.rationale =
                    format!("{} (capped: agentless-first policy)", decision.rationale);
                decision.escalate_if = "validation fails -> ask human before escalating".into();
            }
            AutonomyMode::SingleAgent if decision.level != L::SingleAgent => {
                decision.level = L::SingleAgent;
                decision.rationale =
                    format!("{} (pinned: single-agent policy)", decision.rationale);
            }
            AutonomyMode::MultiTrajectory if decision.level < L::MultiTrajectory => {
                decision.level = L::MultiTrajectory;
                decision.rationale =
                    format!("{} (floored: multi-trajectory policy)", decision.rationale);
            }
            _ => {}
        }
        decision
    }
}

/// Verification portfolio preset (PatchProof kinds). Presets rewrite
/// the toggles + confidence floor below.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationPreset {
    Light,
    #[default]
    Standard,
    Strict,
    Custom,
}

impl VerificationPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Standard => "standard",
            Self::Strict => "strict",
            Self::Custom => "custom",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Light => Self::Standard,
            Self::Standard => Self::Strict,
            Self::Strict => Self::Light,
            Self::Custom => Self::Standard,
        }
    }
}

/// Which independent checks a patch must carry before it is ready for
/// human review. Self-review is never sufficient alone (research
/// rule, enforced in [`VerificationConfig::assess`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VerificationConfig {
    pub preset: VerificationPreset,
    pub regression_tests: bool,
    pub hidden_tests: bool,
    pub property_tests: bool,
    pub mutation_testing: bool,
    pub static_analysis: bool,
    pub security_scan: bool,
    pub independent_review: bool,
    pub self_review: bool,
    /// PatchProof confidence floor (0–1) for ready-for-review.
    pub min_confidence: f32,
}

impl Default for VerificationConfig {
    fn default() -> Self {
        let mut cfg = Self {
            preset: VerificationPreset::Standard,
            regression_tests: true,
            hidden_tests: false,
            property_tests: false,
            mutation_testing: false,
            static_analysis: true,
            security_scan: false,
            independent_review: false,
            self_review: true,
            min_confidence: 0.7,
        };
        cfg.apply_preset(VerificationPreset::Standard);
        cfg
    }
}

impl VerificationConfig {
    pub fn apply_preset(&mut self, preset: VerificationPreset) {
        self.preset = preset;
        match preset {
            VerificationPreset::Light => {
                *self = Self {
                    preset,
                    regression_tests: true,
                    hidden_tests: false,
                    property_tests: false,
                    mutation_testing: false,
                    static_analysis: false,
                    security_scan: false,
                    independent_review: false,
                    self_review: true,
                    min_confidence: 0.5,
                };
            }
            VerificationPreset::Standard => {
                *self = Self {
                    preset,
                    regression_tests: true,
                    hidden_tests: false,
                    property_tests: true,
                    mutation_testing: false,
                    static_analysis: true,
                    security_scan: true,
                    independent_review: false,
                    self_review: true,
                    min_confidence: 0.7,
                };
            }
            VerificationPreset::Strict => {
                *self = Self {
                    preset,
                    regression_tests: true,
                    hidden_tests: true,
                    property_tests: true,
                    mutation_testing: true,
                    static_analysis: true,
                    security_scan: true,
                    independent_review: true,
                    self_review: false,
                    min_confidence: 0.85,
                };
            }
            VerificationPreset::Custom => {}
        }
    }

    /// Enabled portfolio kinds, in independence order.
    pub fn required_kinds(&self) -> Vec<crate::core::research::VerificationKind> {
        use crate::core::research::VerificationKind as K;
        let mut kinds = Vec::new();
        for (on, kind) in [
            (self.hidden_tests, K::HiddenTests),
            (self.regression_tests, K::RegressionTests),
            (self.mutation_testing, K::MutationTesting),
            (self.property_tests, K::PropertyTests),
            (self.independent_review, K::IndependentReview),
            (self.static_analysis, K::StaticAnalysis),
            (self.security_scan, K::SecurityScan),
            (self.self_review, K::SelfReview),
        ] {
            if on {
                kinds.push(kind);
            }
        }
        kinds
    }

    /// Gate a PatchProof against this portfolio: every required kind
    /// present and passing, execution evidence present, confidence at
    /// or above the floor. Consumption: patch-apply / review gate in
    /// the agent host; panels show the portfolio + floor.
    pub fn assess(&self, proof: &crate::core::research::PatchProof) -> Result<(), String> {
        use crate::core::research::VerificationKind as K;
        for kind in self.required_kinds() {
            match proof.results.iter().find(|r| r.kind == kind) {
                None => return Err(format!("missing required verification: {kind:?}")),
                Some(r) if !r.passed => {
                    return Err(format!("verification failed: {kind:?} ({})", r.detail));
                }
                _ => {}
            }
        }
        let execution = proof.results.iter().any(|r| {
            r.passed
                && matches!(
                    r.kind,
                    K::RegressionTests | K::HiddenTests | K::PropertyTests | K::MutationTesting
                )
        });
        if !execution {
            return Err("no passing execution-grounded verification".into());
        }
        if proof.confidence() < f64::from(self.min_confidence) {
            return Err(format!(
                "confidence {:.0}% below floor {:.0}%",
                proof.confidence() * 100.0,
                self.min_confidence * 100.0
            ));
        }
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        if !(0.0..=1.0).contains(&self.min_confidence) {
            bail!("Verification min_confidence must be 0–1");
        }
        if self.required_kinds().is_empty() {
            bail!("Verification portfolio must enable at least one check");
        }
        Ok(())
    }
}

/// Agent budget preset: tokens + cost + wall time per task tree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetPreset {
    Frugal,
    #[default]
    Balanced,
    Deep,
    /// No caps (0 in every dimension).
    Uncapped,
    Custom,
}

impl BudgetPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Frugal => "frugal",
            Self::Balanced => "balanced",
            Self::Deep => "deep",
            Self::Uncapped => "uncapped",
            Self::Custom => "custom",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Frugal => Self::Balanced,
            Self::Balanced => Self::Deep,
            Self::Deep => Self::Uncapped,
            Self::Uncapped => Self::Frugal,
            Self::Custom => Self::Balanced,
        }
    }
}

/// Per-task-tree budget. `0` = uncapped in that dimension (same
/// convention as `core::agent_roster::AgentBudget`). Complements the
/// older step/timeout knobs on AgentConfig: those bound one worker,
/// this bounds the whole tree's spend. Consumption: delegation host
/// seeds roster budgets from [`BudgetConfig::agent_budget`] and stops
/// the tree when [`BudgetConfig::exceeded`] fires.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BudgetConfig {
    pub preset: BudgetPreset,
    pub max_tokens: u64,
    pub max_cost_cents: u64,
    pub max_wall_secs: u64,
}

impl Default for BudgetConfig {
    fn default() -> Self {
        let mut cfg = Self {
            preset: BudgetPreset::Balanced,
            max_tokens: 0,
            max_cost_cents: 0,
            max_wall_secs: 0,
        };
        cfg.apply_preset(BudgetPreset::Balanced);
        cfg
    }
}

impl BudgetConfig {
    pub fn apply_preset(&mut self, preset: BudgetPreset) {
        self.preset = preset;
        match preset {
            BudgetPreset::Frugal => {
                self.max_tokens = 200_000;
                self.max_cost_cents = 100;
                self.max_wall_secs = 600;
            }
            BudgetPreset::Balanced => {
                self.max_tokens = 2_000_000;
                self.max_cost_cents = 1_000;
                self.max_wall_secs = 3_600;
            }
            BudgetPreset::Deep => {
                self.max_tokens = 20_000_000;
                self.max_cost_cents = 10_000;
                self.max_wall_secs = 14_400;
            }
            BudgetPreset::Uncapped => {
                self.max_tokens = 0;
                self.max_cost_cents = 0;
                self.max_wall_secs = 0;
            }
            BudgetPreset::Custom => {}
        }
    }

    pub fn agent_budget(&self) -> crate::core::agent_roster::AgentBudget {
        crate::core::agent_roster::AgentBudget::new(self.max_tokens, self.max_cost_cents)
    }

    /// First exceeded dimension, if any.
    pub fn exceeded(&self, tokens: u64, cost_cents: u64, wall_secs: u64) -> Option<&'static str> {
        if self.max_tokens > 0 && tokens > self.max_tokens {
            Some("token budget")
        } else if self.max_cost_cents > 0 && cost_cents > self.max_cost_cents {
            Some("cost budget")
        } else if self.max_wall_secs > 0 && wall_secs > self.max_wall_secs {
            Some("wall-time budget")
        } else {
            None
        }
    }

    /// Fraction of the tightest capped dimension consumed (0–1).
    pub fn fraction(&self, tokens: u64, cost_cents: u64, wall_secs: u64) -> f64 {
        let frac = |used: u64, cap: u64| {
            if cap > 0 {
                used as f64 / cap as f64
            } else {
                0.0
            }
        };
        frac(tokens, self.max_tokens)
            .max(frac(cost_cents, self.max_cost_cents))
            .max(frac(wall_secs, self.max_wall_secs))
            .clamp(0.0, 1.0)
    }
}

/// Trajectory-monitor thresholds (RP-05). Defaults match the research
/// core's hardcoded values; these knobs make them policy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrajectoryConfig {
    pub enabled: bool,
    /// Patch oscillations at/above this stop the run.
    pub max_patch_oscillations: u32,
    /// Steps without a milestone before relocalizing.
    pub max_steps_since_milestone: u32,
    /// Repeated-observation clusters before context compression.
    pub max_repeated_observations: u32,
    /// Budget fraction (with stale milestone) that asks the human.
    pub budget_ask_fraction: f32,
}

impl Default for TrajectoryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_patch_oscillations: 3,
            max_steps_since_milestone: 25,
            max_repeated_observations: 3,
            budget_ask_fraction: 0.9,
        }
    }
}

impl TrajectoryConfig {
    /// Configured counterpart of `TrajectoryMonitor::action`.
    /// Consumption: agent loop feeds observations/patch hashes to a
    /// monitor and acts on this verdict each step.
    pub fn action(
        &self,
        monitor: &crate::core::research::TrajectoryMonitor,
        budget_fraction_used: f64,
    ) -> crate::core::research::TrajectoryAction {
        use crate::core::research::TrajectoryAction as A;
        if !self.enabled {
            return A::Continue;
        }
        if monitor.patch_oscillations >= self.max_patch_oscillations.max(1) {
            return A::Stop;
        }
        if budget_fraction_used >= f64::from(self.budget_ask_fraction)
            && monitor.steps_since_milestone > 10
        {
            return A::AskHuman;
        }
        if monitor.repeated_observations() >= self.max_repeated_observations.max(1) {
            return A::CompressContext;
        }
        if monitor.steps_since_milestone > self.max_steps_since_milestone {
            return A::Relocalize;
        }
        if monitor.patch_oscillations >= 1 {
            return A::AddVerifier;
        }
        A::Continue
    }

    fn validate(&self) -> Result<()> {
        if !(0.0..=1.0).contains(&self.budget_ask_fraction) {
            bail!("Trajectory budget_ask_fraction must be 0–1");
        }
        Ok(())
    }
}

/// Whole-context-pack budget. Distinct from
/// `retrieval.agent_context_bytes` (the retrieved slice) and
/// `onnx.context_length` (model window): this caps compiled evidence
/// handed to a task. Consumption: `ai_spine::ContextPack::new`
/// callers pass `budget_chars` instead of the spine default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContextConfig {
    pub budget_chars: usize,
}

impl Default for ContextConfig {
    fn default() -> Self {
        Self {
            budget_chars: crate::core::ai_spine::DEFAULT_BUDGET_CHARS,
        }
    }
}

/// MCP authority ceiling per server (RP-06 lattice levels). Mirrors
/// `core::research::Authority` as a serializable config value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthorityCeiling {
    Read,
    Draft,
    Write,
    /// Default: matches the lattice's unknown-tool scrutiny level, so
    /// existing servers keep working until the user tightens them.
    #[default]
    Execute,
    Delegate,
    Payment,
}

impl AuthorityCeiling {
    pub fn label(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Draft => "draft",
            Self::Write => "write",
            Self::Execute => "execute",
            Self::Delegate => "delegate",
            Self::Payment => "payment",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Read => Self::Draft,
            Self::Draft => Self::Write,
            Self::Write => Self::Execute,
            Self::Execute => Self::Delegate,
            Self::Delegate => Self::Payment,
            Self::Payment => Self::Read,
        }
    }
    pub fn to_authority(self) -> crate::core::research::Authority {
        use crate::core::research::Authority as A;
        match self {
            Self::Read => A::Read,
            Self::Draft => A::Draft,
            Self::Write => A::Write,
            Self::Execute => A::Execute,
            Self::Delegate => A::Delegate,
            Self::Payment => A::Payment,
        }
    }
}

/// Persisted per-server MCP policy, keyed by discovered server name.
/// Servers not listed use the defaults (enabled, execute ceiling,
/// global sampling budget).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpServerConfig {
    pub enabled: bool,
    pub authority_ceiling: AuthorityCeiling,
    /// Tool names (un-namespaced) disabled on this server.
    pub disabled_tools: Vec<String>,
    /// Per-server sampling budget override; `None` = global budget.
    pub sampling_budget_cents: Option<u64>,
}

impl Default for McpServerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            authority_ceiling: AuthorityCeiling::default(),
            disabled_tools: Vec::new(),
            sampling_budget_cents: None,
        }
    }
}

/// MCP policy: per-server enable/authority/tool choices plus the
/// sampling gate. Persisted here so panel choices survive restarts
/// (the hub view alone was runtime-only).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpConfig {
    pub servers: std::collections::BTreeMap<String, McpServerConfig>,
    /// Global per-server sampling budget (cents); 0 = sampling off.
    pub sampling_budget_cents: u64,
    pub sampling_require_approval: bool,
    /// Sampling model allowlist; empty = any model.
    pub sampling_allowed_models: Vec<String>,
    /// MCP call trace entries retained in the panel log.
    pub trace_log_capacity: usize,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            servers: std::collections::BTreeMap::new(),
            sampling_budget_cents: 0,
            sampling_require_approval: true,
            sampling_allowed_models: Vec::new(),
            trace_log_capacity: 200,
        }
    }
}

impl McpConfig {
    pub fn server(&self, name: &str) -> McpServerConfig {
        self.servers.get(name).cloned().unwrap_or_default()
    }
    pub fn server_enabled(&self, name: &str) -> bool {
        self.server(name).enabled
    }
    pub fn tool_enabled(&self, server: &str, tool: &str) -> bool {
        let cfg = self.server(server);
        cfg.enabled && !cfg.disabled_tools.iter().any(|t| t == tool)
    }
    pub fn ceiling(&self, server: &str) -> AuthorityCeiling {
        self.server(server).authority_ceiling
    }
    pub fn sampling_budget_for(&self, server: &str) -> u64 {
        self.server(server)
            .sampling_budget_cents
            .unwrap_or(self.sampling_budget_cents)
    }
    /// The sampling policy this config authorizes. Consumption: app
    /// state seeds `mcp_sampling` from this at startup and on save;
    /// the snapshot already renders the effective policy from here.
    pub fn sampling_policy(&self) -> crate::core::mcp_hub::SamplingPolicy {
        crate::core::mcp_hub::SamplingPolicy {
            per_server_budget_cents: self.sampling_budget_cents,
            spent: Vec::new(),
            require_approval: self.sampling_require_approval,
            allowed_models: self.sampling_allowed_models.clone(),
        }
    }
    /// Overlay persisted choices onto a discovered hub view: disabled
    /// servers/tools stay disabled across refreshes and restarts.
    /// Consumption: `mcp_hub_refresh` in app.rs (snapshot applies it
    /// for display today).
    pub fn apply_to_hub(&self, hub: &mut crate::core::mcp_hub::Hub) {
        for server in &mut hub.servers {
            if let Some(cfg) = self.servers.get(&server.name) {
                server.enabled = cfg.enabled;
                for tool in &cfg.disabled_tools {
                    if !server.disabled_tools.contains(tool) {
                        server.disabled_tools.push(tool.clone());
                    }
                }
            }
        }
    }
    pub fn toggle_server(&mut self, name: &str) -> bool {
        let cfg = self.servers.entry(name.to_string()).or_default();
        cfg.enabled = !cfg.enabled;
        cfg.enabled
    }
    pub fn toggle_tool(&mut self, server: &str, tool: &str) -> bool {
        let cfg = self.servers.entry(server.to_string()).or_default();
        if let Some(pos) = cfg.disabled_tools.iter().position(|t| t == tool) {
            cfg.disabled_tools.remove(pos);
            true
        } else {
            cfg.disabled_tools.push(tool.to_string());
            false
        }
    }
    pub fn cycle_ceiling(&mut self, name: &str) -> AuthorityCeiling {
        let cfg = self.servers.entry(name.to_string()).or_default();
        cfg.authority_ceiling = cfg.authority_ceiling.next();
        cfg.authority_ceiling
    }
    /// Cycle a server's sampling override: global -> $1 -> $5 -> $25
    /// -> $0 (off) -> global.
    pub fn cycle_sampling_budget(&mut self, name: &str) -> Option<u64> {
        let cfg = self.servers.entry(name.to_string()).or_default();
        cfg.sampling_budget_cents = match cfg.sampling_budget_cents {
            None => Some(100),
            Some(100) => Some(500),
            Some(500) => Some(2500),
            Some(2500) => Some(0),
            // Explicit 0 (off even if the global budget rises) wraps
            // back to inheriting the global budget.
            Some(_) => None,
        };
        cfg.sampling_budget_cents
    }
}

/// One A2A peer (remote agent) the user has configured. The agent
/// card fields are what the peer advertises; `endpoint` is where its
/// A2A JSON-RPC surface lives. No credentials are stored here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct A2aPeerConfig {
    pub id: String,
    pub name: String,
    pub endpoint: String,
    pub enabled: bool,
    pub authority_ceiling: AuthorityCeiling,
    /// Advertised skills from the peer's agent card.
    pub skills: Vec<String>,
}

impl Default for A2aPeerConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            endpoint: String::new(),
            enabled: true,
            authority_ceiling: AuthorityCeiling::Draft,
            skills: Vec::new(),
        }
    }
}

/// Defaults stamped onto every new delegation contract.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContractDefaults {
    /// Wall-clock deadline for the contracted task; 0 = none.
    pub deadline_secs: u64,
    /// May the contracted agent subdelegate further?
    pub allow_subdelegation: bool,
    /// Human approval required before execution begins.
    pub require_approval: bool,
    /// Deepest delegation chain under a contract.
    pub max_depth: usize,
    pub budget_tokens: u64,
    pub budget_cost_cents: u64,
}

impl Default for ContractDefaults {
    fn default() -> Self {
        Self {
            deadline_secs: 3600,
            allow_subdelegation: false,
            require_approval: true,
            max_depth: 2,
            budget_tokens: 500_000,
            budget_cost_cents: 250,
        }
    }
}

/// A2A policy: configured peers + contract defaults. Consumption:
/// delegation host lists `enabled_peers` as delegate targets and
/// stamps contracts via [`A2aConfig::new_contract`]; deadline and
/// subdelegation enforcement live with the host (AgentContract has
/// no deadline field yet — coordinator note).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct A2aConfig {
    pub peers: Vec<A2aPeerConfig>,
    pub contract: ContractDefaults,
}

impl A2aConfig {
    pub fn enabled_peers(&self) -> Vec<&A2aPeerConfig> {
        self.peers.iter().filter(|p| p.enabled).collect()
    }
    pub fn toggle_peer(&mut self, id: &str) -> Option<bool> {
        let peer = self.peers.iter_mut().find(|p| p.id == id)?;
        peer.enabled = !peer.enabled;
        Some(peer.enabled)
    }
    pub fn cycle_peer_ceiling(&mut self, id: &str) -> Option<AuthorityCeiling> {
        let peer = self.peers.iter_mut().find(|p| p.id == id)?;
        peer.authority_ceiling = peer.authority_ceiling.next();
        Some(peer.authority_ceiling)
    }
    /// A contract pre-stamped with the configured budget and the
    /// approval/deadline terms as verification criteria text (the
    /// structured fields land when AgentContract grows them).
    pub fn new_contract(
        &self,
        id: impl Into<String>,
        agent_id: impl Into<String>,
        title: impl Into<String>,
    ) -> crate::core::agent_roster::AgentContract {
        let d = &self.contract;
        let mut criteria = Vec::new();
        if d.require_approval {
            criteria.push("human approval required before execution".to_string());
        }
        if d.deadline_secs > 0 {
            criteria.push(format!("deadline {}s from approval", d.deadline_secs));
        }
        criteria.push(if d.allow_subdelegation {
            format!("subdelegation allowed to depth {}", d.max_depth)
        } else {
            "no subdelegation".to_string()
        });
        crate::core::agent_roster::AgentContract::new(id, agent_id, title)
            .with_budget(crate::core::agent_roster::AgentBudget::new(
                d.budget_tokens,
                d.budget_cost_cents,
            ))
            .with_verification_criteria(criteria)
    }
    fn validate(&self) -> Result<()> {
        let mut ids = std::collections::BTreeSet::new();
        for peer in &self.peers {
            if peer.id.trim().is_empty() || !ids.insert(peer.id.clone()) {
                bail!("A2A peer ids must be non-empty and unique");
            }
            if !(peer.endpoint.starts_with("https://") || peer.endpoint.starts_with("http://")) {
                bail!(
                    "A2A peer {} endpoint must start with http:// or https://",
                    peer.id
                );
            }
        }
        if !(1..=8).contains(&self.contract.max_depth) {
            bail!("A2A contract max_depth must be 1–8");
        }
        Ok(())
    }
}

/// The whole AI policy block (`agent.ai` in settings JSON).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    pub autonomy: AutonomyConfig,
    pub verification: VerificationConfig,
    pub budget: BudgetConfig,
    pub trajectory: TrajectoryConfig,
    pub context: ContextConfig,
    pub mcp: McpConfig,
    pub a2a: A2aConfig,
}

/// One row of the shared AI-settings model both surfaces render.
/// `id` is the stable key [`AiConfig::cycle`] acts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiSettingRow {
    pub id: &'static str,
    pub group: &'static str,
    pub label: String,
    pub value: String,
    pub hint: &'static str,
}

fn on_off(on: bool) -> String {
    if on { "on".into() } else { "off".into() }
}

fn cap_label(value: u64, unit: &str) -> String {
    if value == 0 {
        "uncapped".into()
    } else {
        format!("{value} {unit}")
    }
}

impl AiConfig {
    pub fn validate(&self) -> Result<()> {
        self.verification.validate()?;
        self.trajectory.validate()?;
        self.a2a.validate()?;
        if !(1_000..=1_000_000).contains(&self.context.budget_chars) {
            bail!("Context budget must be 1000–1000000 chars");
        }
        if self.mcp.trace_log_capacity > 10_000 {
            bail!("MCP trace log capacity must be at most 10000");
        }
        Ok(())
    }

    /// Apply an autonomy preset: routing mode + trajectory strictness
    /// move together (the task-oriented knob).
    pub fn apply_autonomy_preset(&mut self, preset: AutonomyPreset) {
        self.autonomy.preset = preset;
        match preset {
            AutonomyPreset::Cautious => {
                self.autonomy.mode = AutonomyMode::AgentlessFirst;
                self.trajectory.max_patch_oscillations = 2;
                self.trajectory.max_steps_since_milestone = 12;
                self.trajectory.max_repeated_observations = 2;
                self.trajectory.budget_ask_fraction = 0.7;
            }
            AutonomyPreset::Balanced => {
                self.autonomy.mode = AutonomyMode::LeastNecessary;
                self.trajectory = TrajectoryConfig {
                    enabled: self.trajectory.enabled,
                    ..TrajectoryConfig::default()
                };
            }
            AutonomyPreset::Autonomous => {
                self.autonomy.mode = AutonomyMode::SingleAgent;
                self.trajectory.max_patch_oscillations = 5;
                self.trajectory.max_steps_since_milestone = 50;
                self.trajectory.max_repeated_observations = 5;
                self.trajectory.budget_ask_fraction = 0.95;
            }
            AutonomyPreset::Custom => {}
        }
    }

    /// Delegation narrowing: a child may tighten, never widen, the
    /// parent's AI policy. MCP/A2A peer lists are machine-level (like
    /// ONNX/retrieval) and inherit from the parent wholesale.
    pub fn narrowed_by(&self, parent: &AiConfig) -> AiConfig {
        let mut child = self.clone();
        if child.autonomy.mode.cap() > parent.autonomy.mode.cap() {
            child.autonomy.mode = parent.autonomy.mode;
            child.autonomy.preset = AutonomyPreset::Custom;
        }
        // Verification: union of required kinds, stricter floor.
        let v = &mut child.verification;
        let p = &parent.verification;
        v.regression_tests |= p.regression_tests;
        v.hidden_tests |= p.hidden_tests;
        v.property_tests |= p.property_tests;
        v.mutation_testing |= p.mutation_testing;
        v.static_analysis |= p.static_analysis;
        v.security_scan |= p.security_scan;
        v.independent_review |= p.independent_review;
        v.min_confidence = v.min_confidence.max(p.min_confidence);
        v.preset = VerificationPreset::Custom;
        // Budgets: tightest cap wins; 0 (uncapped) loses to any cap.
        let tighten = |child_cap: u64, parent_cap: u64| match (child_cap, parent_cap) {
            (0, p) => p,
            (c, 0) => c,
            (c, p) => c.min(p),
        };
        child.budget.max_tokens = tighten(child.budget.max_tokens, parent.budget.max_tokens);
        child.budget.max_cost_cents =
            tighten(child.budget.max_cost_cents, parent.budget.max_cost_cents);
        child.budget.max_wall_secs =
            tighten(child.budget.max_wall_secs, parent.budget.max_wall_secs);
        child.budget.preset = BudgetPreset::Custom;
        // Trajectory: monitor stays on if either side wants it, with
        // the stricter thresholds.
        child.trajectory.enabled |= parent.trajectory.enabled;
        child.trajectory.max_patch_oscillations = child
            .trajectory
            .max_patch_oscillations
            .min(parent.trajectory.max_patch_oscillations);
        child.trajectory.max_steps_since_milestone = child
            .trajectory
            .max_steps_since_milestone
            .min(parent.trajectory.max_steps_since_milestone);
        child.trajectory.max_repeated_observations = child
            .trajectory
            .max_repeated_observations
            .min(parent.trajectory.max_repeated_observations);
        child.trajectory.budget_ask_fraction = child
            .trajectory
            .budget_ask_fraction
            .min(parent.trajectory.budget_ask_fraction);
        child.context.budget_chars = child.context.budget_chars.min(parent.context.budget_chars);
        child.mcp.clone_from(&parent.mcp);
        child.a2a.clone_from(&parent.a2a);
        child.a2a.contract.allow_subdelegation &= parent.a2a.contract.allow_subdelegation;
        child
    }

    /// Compact one-line summary for panel headers / status strips.
    pub fn summary_line(&self) -> String {
        format!(
            "autonomy {} · verify {} (≥{:.0}%) · budget {} · context {} chars · MCP sampling {} · A2A {} peer(s)",
            self.autonomy.preset.label(),
            self.verification.preset.label(),
            self.verification.min_confidence * 100.0,
            self.budget.preset.label(),
            self.context.budget_chars,
            crate::core::mcp_hub::format_cents(self.mcp.sampling_budget_cents),
            self.a2a.enabled_peers().len(),
        )
    }

    /// The shared settings rows (presets first, raw knobs under them).
    pub fn rows(&self) -> Vec<AiSettingRow> {
        let row = |id, group, label: &str, value: String, hint| AiSettingRow {
            id,
            group,
            label: label.to_string(),
            value,
            hint,
        };
        let v = &self.verification;
        let b = &self.budget;
        let t = &self.trajectory;
        let c = &self.a2a.contract;
        vec![
            row(
                "autonomy_preset",
                "Autonomy",
                "Autonomy preset",
                self.autonomy.preset.label().into(),
                "cautious / balanced / autonomous: routing + monitor strictness",
            ),
            row(
                "autonomy_mode",
                "Autonomy",
                "Routing mode",
                self.autonomy.mode.label().into(),
                "least-autonomy-necessary router, capped or floored",
            ),
            row(
                "verification_preset",
                "Verification",
                "Verification preset",
                v.preset.label().into(),
                "light / standard / strict portfolio",
            ),
            row(
                "verify_regression",
                "Verification",
                "Regression tests",
                on_off(v.regression_tests),
                "execution-grounded, hard-fail",
            ),
            row(
                "verify_hidden",
                "Verification",
                "Hidden tests",
                on_off(v.hidden_tests),
                "held-out oracle, strongest weight",
            ),
            row(
                "verify_property",
                "Verification",
                "Property tests",
                on_off(v.property_tests),
                "invariants over generated cases",
            ),
            row(
                "verify_mutation",
                "Verification",
                "Mutation testing",
                on_off(v.mutation_testing),
                "kills mutants or the tests are weak",
            ),
            row(
                "verify_static",
                "Verification",
                "Static analysis",
                on_off(v.static_analysis),
                "lint / type / clippy gate",
            ),
            row(
                "verify_security",
                "Verification",
                "Security scan",
                on_off(v.security_scan),
                "hard-fail on findings",
            ),
            row(
                "verify_independent",
                "Verification",
                "Independent review",
                on_off(v.independent_review),
                "different model/human than author",
            ),
            row(
                "verify_self",
                "Verification",
                "Self-review",
                on_off(v.self_review),
                "weakest; never sufficient alone",
            ),
            row(
                "min_confidence",
                "Verification",
                "Confidence floor",
                format!("{:.0}%", v.min_confidence * 100.0),
                "PatchProof portfolio score required for review",
            ),
            row(
                "budget_preset",
                "Budget",
                "Budget preset",
                b.preset.label().into(),
                "frugal / balanced / deep / uncapped",
            ),
            row(
                "budget_tokens",
                "Budget",
                "Token budget",
                cap_label(b.max_tokens, "tokens"),
                "per task tree; 0 = uncapped",
            ),
            row(
                "budget_cost",
                "Budget",
                "Cost budget",
                if b.max_cost_cents == 0 {
                    "uncapped".into()
                } else {
                    crate::core::mcp_hub::format_cents(b.max_cost_cents)
                },
                "per task tree",
            ),
            row(
                "budget_wall",
                "Budget",
                "Wall-time budget",
                cap_label(b.max_wall_secs, "s"),
                "per task tree",
            ),
            row(
                "trajectory_enabled",
                "Trajectory",
                "Trajectory monitor",
                on_off(t.enabled),
                "online failure prediction from run shape",
            ),
            row(
                "traj_oscillations",
                "Trajectory",
                "Stop at patch oscillations",
                t.max_patch_oscillations.to_string(),
                "A->B->A patch cycles",
            ),
            row(
                "traj_steps",
                "Trajectory",
                "Relocalize after stale steps",
                t.max_steps_since_milestone.to_string(),
                "steps without a milestone",
            ),
            row(
                "traj_repeated",
                "Trajectory",
                "Compress at repeated observations",
                t.max_repeated_observations.to_string(),
                "same observation clusters",
            ),
            row(
                "context_chars",
                "Context",
                "Context pack budget",
                format!("{} chars", self.context.budget_chars),
                "compiled evidence cap per task",
            ),
            row(
                "mcp_sampling_budget",
                "MCP",
                "Sampling budget / server",
                crate::core::mcp_hub::format_cents(self.mcp.sampling_budget_cents),
                "$0 = servers may not sample completions",
            ),
            row(
                "mcp_sampling_approval",
                "MCP",
                "Sampling approval",
                on_off(self.mcp.sampling_require_approval),
                "ask before a server samples",
            ),
            row(
                "mcp_trace_capacity",
                "MCP",
                "Trace log capacity",
                self.mcp.trace_log_capacity.to_string(),
                "call records retained",
            ),
            row(
                "a2a_deadline",
                "A2A",
                "Contract deadline",
                cap_label(c.deadline_secs, "s"),
                "default for new contracts",
            ),
            row(
                "a2a_subdelegation",
                "A2A",
                "Subdelegation",
                on_off(c.allow_subdelegation),
                "contracted agents may delegate on",
            ),
            row(
                "a2a_approval",
                "A2A",
                "Contract approval",
                on_off(c.require_approval),
                "human approves before execution",
            ),
            row(
                "a2a_max_depth",
                "A2A",
                "Contract max depth",
                c.max_depth.to_string(),
                "deepest delegation chain",
            ),
            row(
                "a2a_budget_tokens",
                "A2A",
                "Contract token budget",
                cap_label(c.budget_tokens, "tokens"),
                "stamped on new contracts",
            ),
            row(
                "a2a_budget_cost",
                "A2A",
                "Contract cost budget",
                if c.budget_cost_cents == 0 {
                    "uncapped".into()
                } else {
                    crate::core::mcp_hub::format_cents(c.budget_cost_cents)
                },
                "stamped on new contracts",
            ),
        ]
    }

    /// Advance one setting to its next value (the panels' click/Enter
    /// action). Editing a raw knob flips its preset to `custom`.
    /// Returns false for an unknown id.
    pub fn cycle(&mut self, id: &str) -> bool {
        fn cycle_u64(value: &mut u64, steps: &[u64]) {
            // Steps may end in 0 (uncapped/off): exact match advances
            // (wrapping), otherwise jump to the next larger step.
            *value = match steps.iter().position(|s| s == value) {
                Some(i) => steps[(i + 1) % steps.len()],
                None => steps
                    .iter()
                    .copied()
                    .filter(|s| *s > *value)
                    .min()
                    .unwrap_or(steps[0]),
            };
        }
        match id {
            "autonomy_preset" => {
                let next = self.autonomy.preset.next();
                self.apply_autonomy_preset(next);
            }
            "autonomy_mode" => {
                self.autonomy.mode = self.autonomy.mode.next();
                self.autonomy.preset = AutonomyPreset::Custom;
            }
            "verification_preset" => {
                let next = self.verification.preset.next();
                self.verification.apply_preset(next);
            }
            "verify_regression" => self.verification.regression_tests ^= true,
            "verify_hidden" => self.verification.hidden_tests ^= true,
            "verify_property" => self.verification.property_tests ^= true,
            "verify_mutation" => self.verification.mutation_testing ^= true,
            "verify_static" => self.verification.static_analysis ^= true,
            "verify_security" => self.verification.security_scan ^= true,
            "verify_independent" => self.verification.independent_review ^= true,
            "verify_self" => self.verification.self_review ^= true,
            "min_confidence" => {
                let cur = self.verification.min_confidence;
                self.verification.min_confidence = [0.5f32, 0.7, 0.85, 0.95]
                    .into_iter()
                    .find(|s| *s > cur + f32::EPSILON)
                    .unwrap_or(0.5);
            }
            "budget_preset" => {
                let next = self.budget.preset.next();
                self.budget.apply_preset(next);
            }
            "budget_tokens" => {
                cycle_u64(
                    &mut self.budget.max_tokens,
                    &[200_000, 2_000_000, 20_000_000, 0],
                );
                self.budget.preset = BudgetPreset::Custom;
            }
            "budget_cost" => {
                cycle_u64(&mut self.budget.max_cost_cents, &[100, 1_000, 10_000, 0]);
                self.budget.preset = BudgetPreset::Custom;
            }
            "budget_wall" => {
                cycle_u64(&mut self.budget.max_wall_secs, &[600, 3_600, 14_400, 0]);
                self.budget.preset = BudgetPreset::Custom;
            }
            "trajectory_enabled" => self.trajectory.enabled ^= true,
            "traj_oscillations" => {
                self.trajectory.max_patch_oscillations =
                    match self.trajectory.max_patch_oscillations {
                        0..=2 => 3,
                        3 => 5,
                        _ => 2,
                    };
                self.autonomy.preset = AutonomyPreset::Custom;
            }
            "traj_steps" => {
                self.trajectory.max_steps_since_milestone =
                    match self.trajectory.max_steps_since_milestone {
                        0..=12 => 25,
                        25 => 50,
                        _ => 12,
                    };
                self.autonomy.preset = AutonomyPreset::Custom;
            }
            "traj_repeated" => {
                self.trajectory.max_repeated_observations =
                    match self.trajectory.max_repeated_observations {
                        0..=2 => 3,
                        3 => 5,
                        _ => 2,
                    };
                self.autonomy.preset = AutonomyPreset::Custom;
            }
            "context_chars" => {
                let cur = self.context.budget_chars;
                self.context.budget_chars = [6_000usize, 12_000, 24_000, 48_000, 96_000]
                    .into_iter()
                    .find(|s| *s > cur)
                    .unwrap_or(6_000);
            }
            "mcp_sampling_budget" => {
                cycle_u64(&mut self.mcp.sampling_budget_cents, &[100, 500, 2_500, 0]);
            }
            "mcp_sampling_approval" => self.mcp.sampling_require_approval ^= true,
            "mcp_trace_capacity" => {
                let cur = self.mcp.trace_log_capacity;
                self.mcp.trace_log_capacity = [50usize, 200, 1_000, 5_000]
                    .into_iter()
                    .find(|s| *s > cur)
                    .unwrap_or(50);
            }
            "a2a_deadline" => {
                cycle_u64(
                    &mut self.a2a.contract.deadline_secs,
                    &[900, 3_600, 14_400, 0],
                );
            }
            "a2a_subdelegation" => self.a2a.contract.allow_subdelegation ^= true,
            "a2a_approval" => self.a2a.contract.require_approval ^= true,
            "a2a_max_depth" => {
                self.a2a.contract.max_depth = match self.a2a.contract.max_depth {
                    1 => 2,
                    2 => 3,
                    3 => 4,
                    _ => 1,
                };
            }
            "a2a_budget_tokens" => {
                cycle_u64(
                    &mut self.a2a.contract.budget_tokens,
                    &[100_000, 500_000, 2_000_000, 0],
                );
            }
            "a2a_budget_cost" => {
                cycle_u64(
                    &mut self.a2a.contract.budget_cost_cents,
                    &[100, 250, 1_000, 0],
                );
            }
            _ => return false,
        }
        if id.starts_with("verify_") || id == "min_confidence" {
            self.verification.preset = VerificationPreset::Custom;
        }
        true
    }
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            backend: "builtin".into(),
            command: String::new(),
            model: String::new(),
            provider: "local".into(),
            endpoint: String::new(),
            local_endpoint: String::new(),
            api_key_env: String::new(),
            instructions: String::new(),
            inherited_instructions: Vec::new(),
            max_steps: 2000,
            read_only: false,
            commands: CommandPolicy::Ask,
            plugins: true,
            allowed_plugins: Vec::new(),
            denied_plugins: Vec::new(),
            skills: Vec::new(),
            sub_agents: true,
            max_delegations: 16,
            task_timeout_secs: 300,
            max_agent_depth: 2,
            max_concurrent_tasks: 8,
            stall_timeout_secs: 150,
            generated_tools: true,
            max_output_tokens: 4096,
            auto_context: true,
            embedding_model: String::new(),
            shell_command: String::new(),
            python_command: String::new(),
            jev_url: String::new(),
            auto_allow_threshold: 0.20,
            block_threshold: 0.75,
            onnx: OnnxConfig::default(),
            retrieval: RetrievalConfig::default(),
            ai: AiConfig::default(),
        }
    }
}

impl AgentConfig {
    /// On-device ONNX inference: no key, no network. `onnx` is accepted as
    /// an alias for `local` in settings files. `auto` (inherit) also
    /// resolves to local for the primary agent.
    pub fn uses_local(&self) -> bool {
        // Explicit local only: "auto" is the inheritance/first-available
        // marker and must not claim the local provider during backend
        // selection (an external ACP agent may still win). The built-in
        // worker normalizes a primary "auto" to local when it runs.
        matches!(self.provider.as_str(), "local" | "onnx")
    }

    /// The user's own OpenAI-compatible endpoint, explicitly selected.
    pub fn uses_custom(&self) -> bool {
        self.provider == "custom"
    }

    pub fn use_local(&mut self) {
        self.backend = "builtin".into();
        self.normalize_for_provider("local");
    }

    /// A model id that only meant something to a remote free-tier gateway:
    /// lane aliases (`free:…`, `…:free`, `…/free`). Such ids are not ONNX
    /// repo ids and must never reach the local model loader.
    pub fn remote_model_id(model: &str) -> bool {
        let model = model.trim();
        model.starts_with("free:") || model.ends_with(":free") || model.ends_with("/free")
    }

    /// Fields that move with the provider. Switching to local scrubs remote
    /// lane model ids (the local server then loads its default model); the
    /// custom endpoint and key variable are preserved but never used or
    /// sent while local inference is selected.
    fn normalize_for_provider(&mut self, provider: &str) {
        match provider {
            "local" => {
                self.provider = "local".into();
                if Self::remote_model_id(&self.model) {
                    self.model.clear();
                }
            }
            "custom" => {
                self.provider = "custom".into();
            }
            _ => unreachable!("normalize_for_provider called with an unknown provider"),
        }
    }

    /// The providers the built-in agent accepts, plus `auto` (inherit).
    pub const CANONICAL_PROVIDERS: [&str; 2] = ["local", "custom"];

    /// Normalize a provider value to its canonical form: trimmed, lowercased,
    /// with the `onnx` alias mapped to `local`.
    pub fn canonical_provider(provider: &str) -> String {
        let value = provider.trim().to_ascii_lowercase();
        match value.as_str() {
            "onnx" => "local".into(),
            _ => value,
        }
    }

    /// Normalize and apply a provider selection. The backend is deliberately
    /// NOT changed here: external ACP backends are selected with Backend.
    /// `auto` keeps its fields untouched (inheritance is resolved later).
    pub fn set_provider(&mut self, provider: &str) -> Result<()> {
        let provider = Self::canonical_provider(provider);
        match provider.as_str() {
            "auto" => {
                self.provider = "auto".into();
                Ok(())
            }
            "local" | "custom" => {
                if self.backend != "builtin" && self.backend != "auto" {
                    self.provider = provider;
                    return Ok(());
                }
                self.normalize_for_provider(&provider);
                Ok(())
            }
            other => bail!(
                "Unknown provider \"{other}\"; choose local (on-device ONNX, default), custom (your own endpoint) or auto (inherit)"
            ),
        }
    }

    pub fn validate(&self) -> Result<()> {
        if !matches!(self.provider.as_str(), "auto" | "local" | "onnx" | "custom") {
            bail!("Provider must be local, custom or auto");
        }
        if self.provider == "custom" && self.endpoint.trim().is_empty() {
            bail!("Set an API base URL before choosing the custom provider");
        }
        self.onnx.validate()?;
        self.retrieval.validate()?;
        self.ai.validate()?;
        if !(1..=3).contains(&self.max_agent_depth) {
            bail!("Agent depth must be 1–3 (root is depth 0)");
        }
        if !(1..=32).contains(&self.max_concurrent_tasks) {
            bail!("Concurrent task limit must be 1–32");
        }
        if !(15..=600).contains(&self.stall_timeout_secs) {
            bail!("Stall timeout must be 15–600 seconds");
        }
        if !(256..=16384).contains(&self.max_output_tokens) {
            bail!("Output token budget must be 256–16384");
        }
        if self.inherited_instructions.len() > 3
            || self
                .inherited_instructions
                .iter()
                .any(|s| s.len() > 16 * 1024)
        {
            bail!("Inherited instruction budget exceeded");
        }
        if self.instructions.len() > 16 * 1024 {
            bail!("Agent instructions must not exceed 16 KiB");
        }
        if !(1..=10_000).contains(&self.max_steps) {
            bail!("Max steps must be between 1 and 10000");
        }
        if !(1..=64).contains(&self.max_delegations) {
            bail!("Delegation limit must be between 1 and 64");
        }
        if !(10..=1800).contains(&self.task_timeout_secs) {
            bail!("Task timeout must be 10–1800 seconds");
        }
        if self.backend.trim().is_empty() {
            bail!("Choose an agent backend");
        }
        if self.backend.trim().eq_ignore_ascii_case("opencode")
            || (self.backend == "custom" && crate::agent::removed_opencode_command(&self.command))
        {
            bail!(
                "OpenCode integration has been removed; choose the built-in or another ACP agent"
            );
        }
        if self.backend == "custom" {
            let argv = crate::plugin::split_command(&self.command);
            if argv.first().is_none_or(|program| program.trim().is_empty()) {
                bail!("A custom ACP agent needs a non-empty command");
            }
        }
        if !(self.endpoint.is_empty()
            || self.endpoint.starts_with("https://")
            || self.endpoint.starts_with("http://"))
        {
            bail!("The API endpoint must start with http:// or https://");
        }
        if !(self.local_endpoint.is_empty()
            || self.local_endpoint.starts_with("https://")
            || self.local_endpoint.starts_with("http://"))
        {
            bail!("The local ONNX endpoint must start with http:// or https://");
        }
        if !self.api_key_env.is_empty()
            && !self
                .api_key_env
                .chars()
                .enumerate()
                .all(|(i, c)| c == '_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit()))
        {
            bail!("API key environment variable must be a variable name, not a secret");
        }
        if !(self.jev_url.is_empty()
            || self.jev_url.starts_with("https://")
            || self.jev_url.starts_with("http://"))
        {
            bail!("The Jev endpoint must start with http:// or https://");
        }
        if !(0.0..=1.0).contains(&self.auto_allow_threshold)
            || !(0.0..=1.0).contains(&self.block_threshold)
            || self.auto_allow_threshold > self.block_threshold
        {
            bail!("Risk thresholds must be 0–1 with auto-allow at or below the block threshold");
        }
        Ok(())
    }

    /// A delegated worker cannot widen its parent's host capabilities.
    pub fn restricted_by(&self, parent: &Self) -> Self {
        let mut child = self.clone();
        child.backend = "builtin".into();
        // Wholesale replacements use clone_from so the child's existing
        // allocations are reused instead of dropped and re-created.
        child
            .inherited_instructions
            .clone_from(&parent.inherited_instructions);
        if !parent.instructions.trim().is_empty() {
            child
                .inherited_instructions
                .push(parent.instructions.clone());
        }
        child.read_only |= parent.read_only;
        child.plugins &= parent.plugins && !child.read_only;
        // A child may narrow its parent's command permissions, never widen them.
        child.commands = if child.read_only {
            CommandPolicy::Deny
        } else {
            child.commands.intersect(parent.commands)
        };
        for name in &parent.denied_plugins {
            if !child.denied_plugins.contains(name) {
                child.denied_plugins.push(name.clone());
            }
        }
        if !parent.allowed_plugins.is_empty() {
            if child.allowed_plugins.is_empty() {
                child.allowed_plugins.clone_from(&parent.allowed_plugins);
            } else {
                child
                    .allowed_plugins
                    .retain(|p| parent.allowed_plugins.contains(p));
            }
            // An empty intersection must not turn into "all plugins".
            if child.allowed_plugins.is_empty() {
                child.plugins = false;
            }
        }
        let inherits_provider = child.provider == "auto"
            && (child.endpoint.is_empty() || child.endpoint == parent.endpoint);
        if inherits_provider {
            if child.endpoint.is_empty() {
                child.endpoint.clone_from(&parent.endpoint);
            }
            child.provider.clone_from(&parent.provider);
        }
        // Children inherit the local inference server too, whether they came
        // from an `auto` provider or explicitly ask for on-device inference.
        if child.uses_local() && child.local_endpoint.is_empty() {
            child.local_endpoint.clone_from(&parent.local_endpoint);
        }
        // ONNX runtime operation is machine-level: every worker talks to the
        // same local server, so the parent's runtime/retrieval configuration
        // (and embedding model) governs the whole delegation tree.
        child.onnx.clone_from(&parent.onnx);
        child.retrieval.clone_from(&parent.retrieval);
        // AI policy narrows down the delegation tree like every other
        // capability: budgets/ceilings only shrink, verification only
        // tightens, subdelegation only turns off.
        child.ai = child.ai.narrowed_by(&parent.ai);
        if child.embedding_model.is_empty() {
            child.embedding_model.clone_from(&parent.embedding_model);
        }
        // Do not accidentally forward a provider's credential to a different
        // explicitly configured specialist endpoint.
        if child.api_key_env.is_empty() && inherits_provider {
            child.api_key_env.clone_from(&parent.api_key_env);
        }
        child.max_steps = child.max_steps.min(parent.max_steps);
        if child.model.is_empty() && inherits_provider {
            child.model.clone_from(&parent.model);
        }
        child.task_timeout_secs = child.task_timeout_secs.min(parent.task_timeout_secs);
        child.sub_agents &= parent.sub_agents;
        child.generated_tools &= parent.generated_tools;
        child.max_agent_depth = child.max_agent_depth.min(parent.max_agent_depth);
        child.max_concurrent_tasks = child.max_concurrent_tasks.min(parent.max_concurrent_tasks);
        child.max_delegations = child.max_delegations.min(parent.max_delegations);
        child.stall_timeout_secs = child.stall_timeout_secs.min(parent.stall_timeout_secs);
        child.max_output_tokens = child.max_output_tokens.min(parent.max_output_tokens);
        // Required project skills survive every generation; each role may add skills.
        let mut inherited = parent.skills.clone();
        for skill in &child.skills {
            if !inherited.contains(skill) {
                inherited.push(skill.clone());
            }
        }
        child.skills = inherited;
        child
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubAgentConfig {
    pub id: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub agent: AgentConfig,
}

impl Default for SubAgentConfig {
    fn default() -> Self {
        Self {
            id: "worker".into(),
            name: "Worker".into(),
            description: String::new(),
            enabled: true,
            agent: AgentConfig {
                backend: "builtin".into(),
                // Specialists inherit the parent's provider unless explicitly set.
                provider: "auto".into(),
                // Sub-agents have full write access by default; a profile
                // opts into read_only explicitly when its role demands it.
                // Writes are governed write orders either way (see
                // builtin_agent::Worker::govern_write).
                read_only: false,
                max_steps: 2000,
                sub_agents: false,
                ..Default::default()
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorConfig {
    pub theme: String,
    pub minimap: bool,
    pub whitespace: bool,
    pub indent_guides: bool,
    pub line_numbers: bool,
    pub word_wrap: Option<bool>,
    pub toolbar: Option<bool>,
    /// Supersampling factor for native image graphics (1.0–4.0).
    /// `--dpi` / `TERMED_DPI` override at startup.
    pub dpi_scale: f32,
    /// Image graphics protocol: empty/`auto` = detect, or `kitty`,
    /// `iterm2`, `quadrant`, `half-block`. `TERMED_IMAGE_PROTOCOL`
    /// overrides at runtime.
    pub image_protocol: String,
    /// Terminal cell size override as `WIDTHxHEIGHT` pixels, e.g. `10x20`.
    /// Empty = detect from the terminal. `TERMED_CELL_PIXELS` overrides.
    pub cell_pixels: String,
    /// Nerd Font file icons. `--nerd-font` / `TERMED_NERD_FONT` also enable.
    pub nerd_font: bool,
    /// Always use the compact phone layout. `--mobile` / `TERMED_MOBILE`
    /// also enable; `--no-toolbar` still wins for the toolbar itself.
    pub mobile: bool,
    /// Force 24-bit color on/off; empty = detect from the terminal.
    /// `TERMED_TRUECOLOR` forces it on at runtime.
    pub truecolor: Option<bool>,
    /// Restore open files/cursors from the last session at startup.
    pub restore_session: bool,
    /// Save dirty files when the terminal loses focus.
    pub autosave_on_focus_loss: bool,
    /// Lines scrolled per mouse-wheel notch.
    pub mouse_wheel_lines: u16,
    /// Invent context-aware AI entries in menus (UE-201..UE-220).
    pub ai_menus: bool,
    /// Most invented AI entries shown per menu (1-24).
    pub ai_menu_cap: u16,
    /// Pin enclosing scope lines at the top of the editor while scrolling.
    pub sticky_scroll: bool,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            theme: String::new(),
            minimap: true,
            whitespace: false,
            indent_guides: true,
            line_numbers: true,
            word_wrap: None,
            toolbar: None,
            dpi_scale: crate::graphics::DEFAULT_DPI_SCALE,
            image_protocol: String::new(),
            cell_pixels: String::new(),
            nerd_font: false,
            mobile: false,
            truecolor: None,
            restore_session: true,
            autosave_on_focus_loss: false,
            mouse_wheel_lines: 3,
            ai_menus: true,
            ai_menu_cap: 8,
            sticky_scroll: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchConfig {
    pub max_results: usize,
    pub ignore_binary: bool,
}
impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            max_results: crate::search::DEFAULT_RESULT_LIMIT,
            ignore_binary: true,
        }
    }
}

/// Unattended-fix analysis policy (see `autofix::Policy`). Persisted so
/// the Backends toggle and its budgets survive restarts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutofixConfig {
    pub enabled: bool,
    /// Apply high-confidence fixes without asking. Off by default.
    pub apply_high_confidence: bool,
    /// Refuse to analyse files larger than this many bytes.
    pub max_file_bytes: u64,
    /// Stop after this many proposals.
    pub max_proposals: usize,
}

impl Default for AutofixConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            apply_high_confidence: false,
            max_file_bytes: 512 * 1024,
            max_proposals: 100,
        }
    }
}

/// Avant-garde suite policy (see `avant` module, AV-01..AV-83;
/// catalogues in `docs/avant-garde.md`, `docs/avant-garde-2027.md`,
/// `docs/avant-garde-everyday.md`, `docs/avant-garde-symbiotic.md`,
/// `docs/avant-garde-faces.md`, `docs/avant-garde-paper-post.md`,
/// and `docs/avant-garde-demoscene.md`).
/// The cores are pure and inert until a host
/// calls them, so the suite ships enabled;
/// hosts consult this config before applying any avant-garde
/// behaviour, and individual features can be turned off by id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AvantConfig {
    /// Master switch for the whole suite.
    pub enabled: bool,
    /// Feature ids (`"AV-01"`..`"AV-83"`) turned off individually.
    pub disabled: Vec<String>,
}

impl Default for AvantConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            disabled: Vec::new(),
        }
    }
}

impl AvantConfig {
    /// Whether feature `id` (e.g. `"AV-07"`) may act under this config.
    pub fn allows(&self, id: &str) -> bool {
        self.enabled && !self.disabled.iter().any(|d| d.as_str() == id)
    }
}

/// Ludicrous AI features (docs/ludicrous-ai.md): twenty command-driven
/// capabilities built on the avant/ai cores. Every value is editable
/// in Settings; features are individually disable-able by id
/// (`L-01`..`L-20`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LudicrousConfig {
    /// Master switch for the whole suite.
    pub enabled: bool,
    /// Feature ids (`"L-01"`..`"L-20"`) turned off individually.
    pub disabled: Vec<String>,
    /// Ghost-completion (telepathy) suggestions enabled.
    pub ghost_completions: bool,
    /// Log every ludicrous-feature invocation to the sovereignty log.
    pub sovereignty_log: bool,
}

impl Default for LudicrousConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            disabled: Vec::new(),
            ghost_completions: true,
            sovereignty_log: true,
        }
    }
}

impl LudicrousConfig {
    /// Whether feature `id` (e.g. `"L-07"`) may act under this config.
    pub fn allows(&self, id: &str) -> bool {
        self.enabled && !self.disabled.iter().any(|d| d.as_str() == id)
    }
}

/// LSP IntelliSense behaviour. Every value is editable in Settings;
/// missing language servers fall back silently to the built-in
/// regex code intelligence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IntellisenseConfig {
    pub enabled: bool,
    /// Per-language server command overrides, e.g.
    /// `{"rust": "rust-analyzer", "python": "pylsp"}`. Empty command
    /// disables that language's server.
    pub servers: std::collections::BTreeMap<String, String>,
    pub completion_auto_trigger: bool,
    /// Characters that open completion while typing.
    pub completion_trigger_chars: String,
    pub completion_max_items: usize,
    pub completion_snippets: bool,
    pub hover: bool,
    pub diagnostics: bool,
    pub diagnostics_underline: bool,
    pub diagnostics_gutter: bool,
    pub inlay_hints: bool,
    pub semantic_tokens: bool,
    pub signature_help: bool,
    pub format_on_save: bool,
    /// rust-analyzer: enable all Cargo features.
    pub rust_all_features: bool,
    /// rust-analyzer: explicit Cargo features (comma-separated in UI).
    pub rust_features: Vec<String>,
    /// rust-analyzer check command: `clippy`, `check` or `none`.
    pub rust_check: String,
    pub rust_proc_macro: bool,
    pub rust_autoimport: bool,
    pub rust_postfix: bool,
    /// Built-in Cargo.toml dependency/version/feature completion.
    pub cargo_completion: bool,
    /// crates.io sparse-index cache lifetime in hours.
    pub cargo_index_ttl_hours: u64,
}

impl Default for IntellisenseConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            servers: std::collections::BTreeMap::new(),
            completion_auto_trigger: true,
            completion_trigger_chars: ".:".into(),
            completion_max_items: 100,
            completion_snippets: true,
            hover: true,
            diagnostics: true,
            diagnostics_underline: true,
            diagnostics_gutter: true,
            inlay_hints: true,
            semantic_tokens: true,
            signature_help: true,
            format_on_save: false,
            rust_all_features: false,
            rust_features: Vec::new(),
            rust_check: "clippy".into(),
            rust_proc_macro: true,
            rust_autoimport: true,
            rust_postfix: true,
            cargo_completion: true,
            cargo_index_ttl_hours: 24,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub version: u32,
    pub search: SearchConfig,
    pub editor: EditorConfig,
    pub agent: AgentConfig,
    pub sub_agents: Vec<SubAgentConfig>,
    pub disabled_skills: Vec<String>,
    pub autofix: AutofixConfig,
    pub avant: AvantConfig,
    pub ludicrous: LudicrousConfig,
    pub intellisense: IntellisenseConfig,
    /// AG-UI streaming server port, started at launch when set.
    /// `--agui-port` / `TERMED_AGUI_PORT` override; empty = off.
    pub agui_port: Option<u16>,
}

impl Default for Preferences {
    fn default() -> Self {
        let worker = SubAgentConfig { id: "worker".into(), name: "Worker".into(),
            description: "General-purpose implementer with full write access".into(),
            agent: AgentConfig { instructions: "Implement the delegated task end to end. Edit and create files as needed; your writes are governed write orders under the same policy as the main agent's. Verify your changes (re-read edited files, search for callers, run the checks the brief names) and report exactly which files you changed and what you verified.".into(), ..SubAgentConfig::default().agent },
            ..Default::default() };
        let reviewer = SubAgentConfig { id: "reviewer".into(), name: "Reviewer".into(),
            description: "Code review and bug analysis".into(),
            agent: AgentConfig { read_only: true, instructions: "Review the requested code. Identify concrete bugs, security risks and missing tests; cite files and lines. Do not edit files.".into(), ..SubAgentConfig::default().agent },
            ..Default::default() };
        let tester = SubAgentConfig { id: "tester".into(), name: "Test planner".into(),
            description: "Test design and coverage analysis".into(),
            agent: AgentConfig { read_only: true, instructions: "Inspect the code and propose focused regression tests, edge cases and verification commands. Do not edit or execute commands.".into(), ..SubAgentConfig::default().agent },
            ..Default::default() };
        let coordinator=SubAgentConfig {id:"coordinator".into(),name:"Coordinator".into(),
            description:"Coordinator that can delegate focused reviews and test planning to grandchildren".into(),
            agent:AgentConfig{backend:"builtin".into(),provider:"auto".into(),read_only:false,commands:CommandPolicy::Deny,plugins:false,max_steps:18,sub_agents:true,
                instructions:"Coordinate a focused investigation. When useful, delegate distinct evidence-based tasks to reviewer and tester, passing relevant findings, scope and acceptance criteria. Collect every result before finishing, verify claims, and report disagreements, blockers and checks not run. Do not edit files or execute commands.".into(),..Default::default()},..Default::default()};
        Self {
            version: 5,
            editor: EditorConfig::default(),
            search: SearchConfig::default(),
            agent: AgentConfig::default(),
            sub_agents: vec![worker, reviewer, tester, coordinator],
            disabled_skills: Vec::new(),
            autofix: AutofixConfig::default(),
            avant: AvantConfig::default(),
            ludicrous: LudicrousConfig::default(),
            intellisense: IntellisenseConfig::default(),
            agui_port: None,
        }
    }
}

pub fn config_dir() -> PathBuf {
    // A relative/empty XDG_CONFIG_HOME would accidentally make settings vary
    // with the current project directory. The XDG spec requires an absolute path.
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| {
            let home = ["HOME", "USERPROFILE"]
                .into_iter()
                .filter_map(std::env::var_os)
                .map(PathBuf::from)
                .find(|path| path.is_absolute());
            #[allow(deprecated)]
            let home = home.or_else(|| std::env::home_dir().filter(|path| path.is_absolute()));
            home.unwrap_or_else(std::env::temp_dir).join(".config")
        })
        .join("termed")
}

/// Old per-workspace settings, used only until user settings are saved.
pub fn settings_path(project: &Path) -> PathBuf {
    project.join(".termed/settings.json")
}

/// Settings used for every workspace, alongside (but separate from) credentials.
pub fn user_settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl Preferences {
    pub fn validate(&self) -> Result<()> {
        if !matches!(self.version, 1..=5) {
            bail!("Unsupported settings version {}", self.version);
        }
        self.agent.validate()?;
        if !(1..=crate::search::MAX_RESULT_LIMIT).contains(&self.search.max_results) {
            bail!("Search result limit must be between 1 and 100000");
        }
        if self.sub_agents.len() > 16 {
            bail!("At most 16 sub-agent profiles are supported");
        }
        let mut seen = std::collections::HashSet::new();
        for p in &self.sub_agents {
            if !valid_id(&p.id) || !seen.insert(&p.id) {
                bail!("Sub-agent IDs must be unique: {}", p.id);
            }
            if p.name.trim().is_empty() {
                bail!("Sub-agents need a display name");
            }
            p.agent
                .validate()
                .with_context(|| format!("Sub-agent {}", p.id))?;
        }
        if !self.editor.theme.is_empty() && crate::theme::load(&self.editor.theme).is_none() {
            bail!("Unknown color theme");
        }
        if !(1..=24).contains(&self.editor.ai_menu_cap) {
            bail!("Editor ai_menu_cap must be between 1 and 24");
        }
        if !(1..=20).contains(&self.editor.mouse_wheel_lines) {
            bail!("Editor mouse_wheel_lines must be between 1 and 20");
        }
        if !(1.0..=4.0).contains(&self.editor.dpi_scale) {
            bail!("Editor dpi_scale must be between 1.0 and 4.0");
        }
        if !matches!(
            self.editor
                .image_protocol
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "" | "auto" | "kitty" | "iterm2" | "iterm" | "quadrant" | "half-block" | "none" | "off"
        ) {
            bail!("Editor image_protocol must be auto, kitty, iterm2, quadrant or half-block");
        }
        if !self.editor.cell_pixels.trim().is_empty()
            && crate::graphics::parse_cell_pixels(&self.editor.cell_pixels).is_none()
        {
            bail!("Editor cell_pixels must look like 10x20 (each side 1–128)");
        }
        if !(1..=1000).contains(&self.intellisense.completion_max_items) {
            bail!("IntelliSense completion_max_items must be 1–1000");
        }
        if !matches!(
            self.intellisense
                .rust_check
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "clippy" | "check" | "none"
        ) {
            bail!("IntelliSense rust_check must be clippy, check or none");
        }
        if self.intellisense.cargo_index_ttl_hours > 24 * 365 {
            bail!("IntelliSense cargo_index_ttl_hours is too large");
        }
        if self.autofix.max_file_bytes == 0 || self.autofix.max_proposals == 0 {
            bail!("Unattended-fix file-size and proposal budgets must be at least 1");
        }
        for id in &self.avant.disabled {
            if crate::avant::by_id(id).is_none() {
                bail!("Unknown avant-garde feature id {id:?} (expected AV-01..AV-83)");
            }
        }
        for id in &self.ludicrous.disabled {
            if crate::ludicrous::by_id(id).is_none() {
                bail!("Unknown ludicrous feature id {id:?} (expected L-01..L-20)");
            }
        }
        Ok(())
    }

    pub fn load(project: &Path) -> Result<Self> {
        let mut value = serde_json::to_value(Self::default())?;
        let mut selected_in_file = false;
        let mut legacy_schema = false;
        let mut file_version = 5;
        // Existing per-project preferences are a migration source only. Once
        // user settings exist, old workspace files cannot override or break
        // the preferences chosen for all folders.
        let user_path = user_settings_path();
        let mut source = None;
        for path in [user_path, settings_path(project)] {
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    source = Some((path, text));
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| format!("Cannot read {}", path.display())),
            }
        }
        if let Some((path, text)) = source {
            let mut overlay: Value = serde_json::from_str(&text)
                .with_context(|| format!("Invalid JSON in {}", path.display()))?;
            if !overlay.is_object() {
                bail!("{} must contain a JSON object", path.display());
            }
            // Version 1 and unversioned files used an anonymous gateway as
            // the implicit built-in provider. Version 5 makes on-device
            // ONNX inference the default; earlier provider selections that
            // no longer exist migrate to local below.
            legacy_schema = overlay
                .get("version")
                .is_none_or(|version| version.as_u64() == Some(1));
            file_version = overlay.get("version").and_then(Value::as_u64).unwrap_or(1) as u32;
            selected_in_file = overlay
                .get("agent")
                .and_then(Value::as_object)
                .is_some_and(|a| {
                    ["backend", "provider", "endpoint"]
                        .iter()
                        .any(|key| a.contains_key(*key))
                });
            prepare_legacy_overlay(&mut overlay);
            merge(&mut value, overlay);
        }
        let mut prefs: Self = serde_json::from_value(value).context("Invalid settings value")?;
        // Preserve an explicit custom ACP environment override for users who
        // have not selected a backend/provider in their settings. It cannot
        // resurrect the removed OpenCode integration.
        let mut environment_agent = false;
        if !selected_in_file
            && let Ok(command) = std::env::var("TERMED_AGENT")
            && command != "builtin"
            && !crate::plugin::split_command(&command).is_empty()
            && !crate::agent::removed_opencode_command(&command)
        {
            prefs.agent.backend = "auto".into();
            prefs.agent.provider = "auto".into();
            environment_agent = true;
        }
        if !matches!(prefs.version, 1..=5) {
            bail!("Unsupported settings version {}", prefs.version);
        }
        migrate_removed_backend(&mut prefs.agent, !environment_agent, legacy_schema);
        for profile in &mut prefs.sub_agents {
            migrate_removed_backend(&mut profile.agent, false, legacy_schema);
        }
        // One-time refresh of the shipped built-in profiles whenever the
        // defaults change (v3: workers became writable; v4: reviewer and
        // tester returned to read-only analysis profiles). Custom
        // profiles are preserved untouched.
        if file_version < 4 {
            refresh_builtin_sub_agents(&mut prefs);
        }
        if file_version < 5 {
            migrate_providers_v5(&mut prefs);
        }
        canonicalize_providers(&mut prefs);
        // Preset labels must tell the truth about the knobs: files from
        // before presets (or hand-edited since) keep their exact knob
        // values and are labelled custom unless they match a mode.
        prefs.agent.onnx.reconcile_preset();
        for profile in &mut prefs.sub_agents {
            profile.agent.onnx.reconcile_preset();
        }
        prefs.version = 5;
        prefs.validate()?;
        Ok(prefs)
    }

    /// Save to the user configuration directory, regardless of the workspace.
    /// The project argument is retained for existing callers.
    pub fn save(&self, _project: &Path) -> Result<()> {
        let prefs = {
            let mut prefs = self.clone();
            canonicalize_providers(&mut prefs);
            prefs.agent.onnx.reconcile_preset();
            for profile in &mut prefs.sub_agents {
                profile.agent.onnx.reconcile_preset();
            }
            prefs
        };
        prefs.validate()?;
        let path = user_settings_path();
        let parent = path.parent().context("User settings path has no parent")?;
        let mut directories = std::fs::DirBuilder::new();
        directories.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            directories.mode(0o700);
        }
        directories
            .create(parent)
            .context("Cannot create user settings directory")?;
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let tmp = parent.join(format!(
            ".settings-{}-{}.tmp",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        // Write a unique sibling and rename only after it is complete. This
        // preserves the previous file on errors and avoids cross-process clashes.
        let result = (|| -> Result<()> {
            let mut file = options.open(&tmp).context("Cannot create user settings")?;
            serde_json::to_writer_pretty(&mut file, &prefs)
                .context("Cannot write user settings")?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&tmp, &path).context("Cannot replace user settings file")?;
            Ok(())
        })();
        let _ = std::fs::remove_file(&tmp);
        result
    }
}

/// Older partial settings used an implicit custom endpoint and specialist
/// provider inheritance. An endpoint with no provider named means the user
/// chose that server: preserve it as the custom provider.
fn prepare_legacy_overlay(overlay: &mut Value) {
    if let Some(agent) = overlay.get_mut("agent").and_then(Value::as_object_mut) {
        let custom_endpoint = agent
            .get("endpoint")
            .and_then(Value::as_str)
            .is_some_and(|url| !url.is_empty());
        if custom_endpoint && !agent.contains_key("provider") {
            agent.insert("provider".into(), Value::String("custom".into()));
        }
    }
    if let Some(profiles) = overlay.get_mut("sub_agents").and_then(Value::as_array_mut) {
        for profile in profiles {
            if let Some(agent) = profile.get_mut("agent").and_then(Value::as_object_mut) {
                agent
                    .entry("provider")
                    .or_insert_with(|| Value::String("auto".into()));
            }
        }
    }
}

/// Settings v3: sub-agents gained full write access. Settings files written
/// by earlier versions carry a complete saved copy of the old read-only
/// built-in profiles, and the settings merge replaces the profile list
/// wholesale — without this refresh the new defaults would never reach
/// existing installs. Built-in profile ids are reset to the current
/// defaults exactly once, at the v2→v3 boundary; user-defined profiles are
/// preserved, and edits to built-ins made afterwards persist as usual.
fn refresh_builtin_sub_agents(prefs: &mut Preferences) {
    let defaults = Preferences::default().sub_agents;
    let default_ids: Vec<String> = defaults.iter().map(|d| d.id.clone()).collect();
    let mut refreshed = defaults;
    // Move (not clone) the user's custom profiles after the defaults.
    for p in std::mem::take(&mut prefs.sub_agents) {
        if !default_ids.contains(&p.id) {
            refreshed.push(p);
        }
    }
    prefs.sub_agents = refreshed;
}

/// Normalize every stored provider value in place (legacy aliases never
/// persist). Deliberately retained values (`auto`) pass through untouched.
fn canonicalize_providers(prefs: &mut Preferences) {
    fn clean_agent(agent: &mut AgentConfig) {
        agent.provider = AgentConfig::canonical_provider(&agent.provider);
        if agent.uses_local()
            && matches!(agent.backend.as_str(), "builtin" | "auto")
            && AgentConfig::remote_model_id(&agent.model)
        {
            agent.model.clear();
        }
    }
    clean_agent(&mut prefs.agent);
    for profile in &mut prefs.sub_agents {
        clean_agent(&mut profile.agent);
    }
}

/// Drop the removed backend and migrate implicit legacy defaults, while
/// preserving explicit custom endpoints and deliberately selected providers.
fn migrate_removed_backend(agent: &mut AgentConfig, primary: bool, legacy_schema: bool) {
    let removed = agent.backend.trim().eq_ignore_ascii_case("opencode")
        || (agent.backend == "custom" && crate::agent::removed_opencode_command(&agent.command));
    let implicit_provider = agent.provider == "auto" && agent.endpoint.is_empty();
    let legacy_auto = primary && legacy_schema && agent.backend == "auto" && implicit_provider;
    if removed || legacy_auto {
        agent.backend = "builtin".into();
        if removed {
            agent.command.clear();
        }
    }
    if primary && (legacy_schema || removed) && agent.backend == "builtin" && implicit_provider {
        agent.provider = "local".into();
    }
    let model = agent.model.to_ascii_lowercase();
    if (removed || legacy_auto || (primary && legacy_schema && implicit_provider))
        && (model.starts_with("opencode/") || model.ends_with("big-pickle"))
    {
        agent.model.clear();
    }
}

/// Settings v5: on-device ONNX inference is the default and the old remote
/// free-tier providers are gone. Any stored provider that no longer exists
/// migrates to local; its endpoint, key variable and lane model id are
/// cleared so nothing silently keeps calling a removed service. Explicit
/// `custom` endpoints and `auto` inheritance are preserved.
fn migrate_providers_v5(prefs: &mut Preferences) {
    fn migrate(agent: &mut AgentConfig) {
        agent.provider = AgentConfig::canonical_provider(&agent.provider);
        if !matches!(agent.provider.as_str(), "local" | "custom" | "auto") {
            agent.provider = "local".into();
            agent.endpoint.clear();
            agent.api_key_env.clear();
            if AgentConfig::remote_model_id(&agent.model) {
                agent.model.clear();
            }
        }
    }
    migrate(&mut prefs.agent);
    for profile in &mut prefs.sub_agents {
        migrate(&mut profile.agent);
    }
}

fn merge(base: &mut Value, overlay: Value) {
    match (base, overlay) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                merge(b.entry(k).or_insert(Value::Null), v);
            }
        }
        (b, o) => *b = o,
    }
}

/// Resolve a workspace path without allowing `..` or existing symlinks to
/// escape the root. Also checks parents of paths that have not been created.
pub fn workspace_path(root: &Path, input: &str) -> Result<PathBuf, String> {
    let root = crate::search::absolute_path(root);
    let input = Path::new(input);
    let path = crate::search::absolute_path(&if input.is_absolute() {
        input.to_path_buf()
    } else {
        root.join(input)
    });
    if !path.starts_with(&root) {
        return Err("Path is outside the workspace".into());
    }
    let mut ancestor = path.as_path();
    loop {
        if let Ok(real) = ancestor.canonicalize() {
            if !real.starts_with(&root) {
                return Err("Path follows a symlink outside the workspace".into());
            }
            break;
        }
        let Some(parent) = ancestor.parent() else {
            break;
        };
        ancestor = parent;
    }
    if crate::credentials::is_private_path(&path) {
        return Err(
            "Local credential files are private and unavailable to agent file/context tools".into(),
        );
    }
    Ok(path)
}

#[cfg(test)]
mod command_policy_tests {
    use super::*;

    #[test]
    fn canonical_provider_maps_aliases_and_normalizes() {
        assert_eq!(AgentConfig::canonical_provider("onnx"), "local");
        assert_eq!(AgentConfig::canonical_provider(" ONNX "), "local");
        assert_eq!(AgentConfig::canonical_provider("local"), "local");
        assert_eq!(AgentConfig::canonical_provider(" Custom "), "custom");
        assert_eq!(AgentConfig::canonical_provider("custom"), "custom");
    }

    #[test]
    fn set_provider_normalizes_the_related_fields() {
        // Switching to local scrubs remote lane model ids; the custom
        // endpoint/key variable are preserved but never used while local.
        let mut lane_first = AgentConfig {
            provider: "custom".into(),
            endpoint: "https://one.example.com/v1".into(),
            api_key_env: "EXAMPLE_API_KEY".into(),
            model: "free:code".into(),
            ..Default::default()
        };
        lane_first.set_provider("local").unwrap();
        assert_eq!(lane_first.provider, "local");
        assert_eq!(lane_first.backend, "builtin");
        assert_eq!(lane_first.endpoint, "https://one.example.com/v1");
        assert!(lane_first.model.is_empty());
        lane_first.validate().unwrap();

        // A real ONNX repo id survives switching to local.
        let mut local_again = AgentConfig {
            model: "onnx-community/Qwen2.5-Coder-0.5B-Instruct".into(),
            ..Default::default()
        };
        local_again.use_local();
        local_again.set_provider("onnx").unwrap();
        assert_eq!(local_again.provider, "local");
        assert_eq!(
            local_again.model,
            "onnx-community/Qwen2.5-Coder-0.5B-Instruct"
        );

        assert!(AgentConfig::default().set_provider("bogus").is_err());
        assert!(
            AgentConfig::default()
                .set_provider("legacy-remote")
                .is_err()
        );
    }

    #[test]
    fn v5_migration_moves_removed_providers_to_local() {
        let mut prefs = Preferences {
            agent: AgentConfig {
                provider: "legacy-remote".into(),
                endpoint: "https://removed.example.com/v1".into(),
                api_key_env: "REMOVED_API_KEY".into(),
                model: "free:code".into(),
                ..Default::default()
            },
            sub_agents: vec![
                SubAgentConfig {
                    id: "legacy-a".into(),
                    agent: AgentConfig {
                        provider: "legacy-gateway".into(),
                        model: "vendor-auto/free".into(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                SubAgentConfig {
                    id: "custom-a".into(),
                    agent: AgentConfig {
                        provider: "custom".into(),
                        endpoint: "http://127.0.0.1:11434/v1".into(),
                        model: "llama3.2".into(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                SubAgentConfig {
                    id: "auto-a".into(),
                    agent: AgentConfig {
                        provider: "auto".into(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        migrate_providers_v5(&mut prefs);
        assert_eq!(prefs.agent.provider, "local");
        assert!(prefs.agent.endpoint.is_empty());
        assert!(prefs.agent.api_key_env.is_empty());
        assert!(prefs.agent.model.is_empty());
        assert_eq!(prefs.sub_agents[0].agent.provider, "local");
        assert!(prefs.sub_agents[0].agent.model.is_empty());
        // Explicit custom and inherit selections are preserved.
        assert_eq!(prefs.sub_agents[1].agent.provider, "custom");
        assert_eq!(prefs.sub_agents[1].agent.model, "llama3.2");
        assert_eq!(prefs.sub_agents[2].agent.provider, "auto");
        prefs.validate().unwrap();
    }

    #[test]
    fn onnx_and_retrieval_defaults_are_research_grade_and_valid() {
        let agent = AgentConfig::default();
        assert_eq!(agent.provider, "local");
        assert_eq!(agent.onnx.precision, "auto");
        assert!(agent.onnx.prefix_cache);
        assert!(agent.retrieval.hybrid);
        assert!(agent.retrieval.persist_index);
        agent.validate().unwrap();
        let mut bad = agent.clone();
        bad.onnx.precision = "q3".into();
        assert!(bad.validate().is_err());
        let mut bad = agent.clone();
        bad.onnx.temperature = 9.0;
        assert!(bad.validate().is_err());
        // Round-trip through settings JSON keeps the nested config.
        let text = serde_json::to_string(&agent).unwrap();
        let back: AgentConfig = serde_json::from_str(&text).unwrap();
        assert_eq!(back.onnx, agent.onnx);
        assert_eq!(back.retrieval, agent.retrieval);
    }

    #[test]
    fn onnx_presets_apply_idempotently_and_validate() {
        for (name, _) in OnnxConfig::PRESETS {
            let mut cfg = OnnxConfig::default();
            cfg.apply_preset(name).unwrap();
            assert_eq!(cfg.preset, *name);
            cfg.validate().unwrap();
            let once = cfg.clone();
            cfg.apply_preset(name).unwrap();
            assert_eq!(cfg, once, "preset {name} is not idempotent");
            if *name != "custom" {
                assert!(
                    cfg.matches_preset(name),
                    "preset {name} does not match itself"
                );
            }
            // A preset never enables privilege hacks.
            assert!(
                !cfg.memory.admin_opt_in,
                "preset {name} enabled admin hacks"
            );
        }
        assert!(OnnxConfig::default().apply_preset("turbo").is_err());
        // Mode-defining knobs actually differ per mode.
        let mut cfg = OnnxConfig::default();
        cfg.apply_preset("cpu-only").unwrap();
        assert_eq!(cfg.execution_providers, ["cpu"]);
        cfg.apply_preset("deterministic").unwrap();
        assert!(cfg.deterministic && cfg.temperature == 0.0 && cfg.seed.is_some());
        cfg.apply_preset("low-memory").unwrap();
        assert!(!cfg.prefix_cache && !cfg.cpu_arena);
        cfg.apply_preset("battery-saver").unwrap();
        assert!(!cfg.allow_spinning && cfg.intra_threads == 2);
    }

    #[test]
    fn onnx_preset_manual_edit_reconciles_to_custom_and_old_json_loads() {
        // Old config JSON without a preset field: knobs preserved exactly,
        // labelled custom after reconcile (q4 is not the balanced mapping).
        let mut old: OnnxConfig = serde_json::from_str(r#"{"precision":"q4"}"#).unwrap();
        assert_eq!(old.precision, "q4");
        old.reconcile_preset();
        assert_eq!(old.preset, "custom");
        assert_eq!(old.precision, "q4");
        // Exact-default old JSON honestly matches balanced.
        let mut old: OnnxConfig = serde_json::from_str("{}").unwrap();
        old.reconcile_preset();
        assert_eq!(old.preset, "balanced");
        // Hand-editing a knob after choosing a mode flips to custom.
        let mut cfg = OnnxConfig::default();
        cfg.apply_preset("gpu").unwrap();
        cfg.intra_threads = 3;
        cfg.reconcile_preset();
        assert_eq!(cfg.preset, "custom");
        assert_eq!(cfg.intra_threads, 3);
        // Preserved fields (admin opt-in) do not break a mode match.
        let mut cfg = OnnxConfig::default();
        cfg.memory.admin_opt_in = true;
        cfg.apply_preset("max-performance").unwrap();
        assert!(cfg.memory.admin_opt_in);
        assert!(cfg.matches_preset("max-performance"));
    }

    #[test]
    fn memory_hacks_default_safe_on_admin_off_and_roundtrip() {
        let memory = MemoryHacksConfig::default();
        // Privilege-requiring hacks stay gated until the explicit opt-in;
        // every individual hack defaults on so opting in engages them.
        assert!(!memory.admin_opt_in);
        assert!(memory.lock_weights && memory.large_pages && memory.priority_boost);
        // Safe hacks run by default.
        assert!(memory.mmap_weights && memory.shared_memory_ipc && memory.p_core_pinning);
        assert!(memory.numa_aware && memory.gpu_pinned_memory && memory.prefetch);
        assert!(memory.protect_index_and_cache);
        assert_eq!(memory.timer_resolution_ms, 1);
        assert_eq!(memory.max_locked_mb, 0);
        assert_eq!(OnnxConfig::default().memory, memory);
        OnnxConfig::default().validate().unwrap();
        // Nested under `memory` in the serialized ONNX config.
        let text = serde_json::to_string(&OnnxConfig::default()).unwrap();
        assert!(
            text.contains("\"memory\":{\"admin_opt_in\":false"),
            "{text}"
        );
        let back: OnnxConfig = serde_json::from_str(&text).unwrap();
        assert_eq!(back.memory, memory);
        // Settings written before the memory block existed load defaults,
        // and a partial block fills the rest from defaults.
        let old: OnnxConfig = serde_json::from_str(r#"{"precision":"q4"}"#).unwrap();
        assert_eq!(old.memory, memory);
        let partial: OnnxConfig =
            serde_json::from_str(r#"{"memory":{"admin_opt_in":true}}"#).unwrap();
        assert!(partial.memory.admin_opt_in);
        assert!(partial.memory.mmap_weights);
        assert_eq!(partial.memory.timer_resolution_ms, 1);
    }

    #[test]
    fn memory_hacks_validation_bounds_timer_and_locked_cap() {
        let mut bad = OnnxConfig::default();
        bad.memory.timer_resolution_ms = 16;
        assert!(bad.validate().is_err());
        let mut bad = OnnxConfig::default();
        bad.memory.max_locked_mb = 1_048_577;
        assert!(bad.validate().is_err());
        let mut edge = OnnxConfig::default();
        edge.memory.timer_resolution_ms = 15;
        edge.memory.max_locked_mb = 1_048_576;
        edge.validate().unwrap();
        edge.memory.timer_resolution_ms = 0;
        edge.validate().unwrap();
    }

    #[test]
    fn provider_edits_leave_external_backends_alone() {
        // Provider settings belong to the built-in agent; an external ACP
        // backend must keep its own model, endpoint and backend untouched.
        let mut external = AgentConfig {
            backend: "external-agent".into(),
            model: "some-model".into(),
            endpoint: "https://ext.example.com/v1".into(),
            ..Default::default()
        };
        external.set_provider("local").unwrap();
        assert_eq!(external.backend, "external-agent");
        assert_eq!(external.provider, "local");
        assert_eq!(external.model, "some-model");
        assert_eq!(external.endpoint, "https://ext.example.com/v1");
    }

    #[test]
    fn canonicalize_providers_drops_aliases_and_keeps_deliberate_auto() {
        let mut prefs = Preferences {
            agent: AgentConfig {
                provider: "ONNX".into(),
                ..Default::default()
            },
            sub_agents: vec![SubAgentConfig {
                agent: AgentConfig {
                    provider: "onnx".into(),
                    ..Default::default()
                },
                ..Default::default()
            }],
            ..Default::default()
        };
        canonicalize_providers(&mut prefs);
        assert_eq!(prefs.agent.provider, "local");
        assert_eq!(prefs.sub_agents[0].agent.provider, "local");

        let mut deliberate = Preferences::default();
        deliberate.agent.provider = "auto".into();
        canonicalize_providers(&mut deliberate);
        assert_eq!(deliberate.agent.provider, "auto");
    }

    #[test]
    fn builtin_refresh_restores_shipped_defaults_and_keeps_custom_profiles() {
        // Simulate an old settings file: the built-ins with stale
        // read_only flags (all read-only, no worker profile) plus one
        // user-defined profile. The refresh must deliver the CURRENT
        // shipped defaults — worker/coordinator writable, reviewer and
        // tester read-only analysis profiles — and keep the custom one.
        let mut prefs = Preferences::default();
        for p in &mut prefs.sub_agents {
            p.agent.read_only = true;
        }
        prefs.sub_agents.retain(|p| p.id != "worker");
        prefs.sub_agents.push(SubAgentConfig {
            id: "mine".into(),
            name: "Mine".into(),
            ..Default::default()
        });
        refresh_builtin_sub_agents(&mut prefs);
        assert_eq!(prefs.sub_agents.len(), 5);
        assert_eq!(prefs.sub_agents[0].id, "worker");
        for id in ["worker", "coordinator"] {
            let p = prefs.sub_agents.iter().find(|p| p.id == id).unwrap();
            assert!(!p.agent.read_only, "{id} must be writable after refresh");
        }
        for id in ["reviewer", "tester"] {
            let p = prefs.sub_agents.iter().find(|p| p.id == id).unwrap();
            assert!(p.agent.read_only, "{id} is a read-only analysis profile");
        }
        assert!(prefs.sub_agents.iter().any(|p| p.id == "mine"));
    }

    #[test]
    fn never_ask_round_trips_through_settings_json() {
        let agent = AgentConfig {
            commands: CommandPolicy::Allow,
            ..Default::default()
        };
        let text = serde_json::to_string(&agent).unwrap();
        assert!(text.contains("\"commands\":\"allow\""), "{text}");
        let back: AgentConfig = serde_json::from_str(&text).unwrap();
        assert_eq!(back.commands, CommandPolicy::Allow);
    }

    #[test]
    fn local_is_default_and_custom_needs_an_endpoint() {
        let local = AgentConfig::default();
        assert!(local.uses_local());
        assert!(!local.uses_custom());
        local.validate().unwrap();
        assert_eq!(
            crate::provider::endpoint(&local),
            crate::provider::LOCAL_ENDPOINT
        );

        // The `onnx` alias is accepted too.
        let alias = AgentConfig {
            provider: "onnx".into(),
            ..Default::default()
        };
        assert!(alias.uses_local());
        alias.validate().unwrap();

        // Custom without an endpoint is rejected; with one it resolves.
        let bare_custom = AgentConfig {
            provider: "custom".into(),
            ..Default::default()
        };
        assert!(bare_custom.validate().is_err());
        let lan = AgentConfig {
            provider: "custom".into(),
            endpoint: "http://192.168.1.20:8080".into(),
            ..Default::default()
        };
        assert!(lan.uses_custom());
        assert_eq!(
            crate::provider::endpoint(&lan),
            "http://192.168.1.20:8080/v1"
        );
        lan.validate().unwrap();

        // A malformed local endpoint is rejected.
        let bad_url = AgentConfig {
            provider: "local".into(),
            local_endpoint: "localhost:8080".into(),
            ..Default::default()
        };
        assert!(bad_url.validate().is_err());
    }

    #[test]
    fn delegated_agents_inherit_the_local_endpoint() {
        let parent = AgentConfig {
            provider: "local".into(),
            local_endpoint: "http://127.0.0.1:9090/v1".into(),
            ..Default::default()
        };
        let child = AgentConfig {
            provider: "auto".into(),
            ..Default::default()
        };
        let restricted = child.restricted_by(&parent);
        assert!(restricted.uses_local());
        assert_eq!(restricted.local_endpoint, "http://127.0.0.1:9090/v1");

        // An explicit local child inherits the endpoint without the provider.
        let local_child = AgentConfig {
            provider: "local".into(),
            ..Default::default()
        };
        let restricted = local_child.restricted_by(&parent);
        assert!(restricted.uses_local());
        assert_eq!(restricted.local_endpoint, "http://127.0.0.1:9090/v1");
    }

    #[test]
    fn delegated_agents_cannot_widen_command_permissions() {
        let child = AgentConfig {
            commands: CommandPolicy::Allow,
            ..Default::default()
        };
        for (parent, expected) in [
            (CommandPolicy::Ask, CommandPolicy::Ask),
            (CommandPolicy::Deny, CommandPolicy::Deny),
            (CommandPolicy::RiskAssessed, CommandPolicy::RiskAssessed),
            (CommandPolicy::Allow, CommandPolicy::Allow),
        ] {
            let parent = AgentConfig {
                commands: parent,
                ..Default::default()
            };
            assert_eq!(child.restricted_by(&parent).commands, expected);
        }
        // A stricter child stays strict.
        let strict = AgentConfig {
            commands: CommandPolicy::Deny,
            ..Default::default()
        };
        let parent = AgentConfig {
            commands: CommandPolicy::Allow,
            ..Default::default()
        };
        assert_eq!(strict.restricted_by(&parent).commands, CommandPolicy::Deny);
    }

    #[test]
    fn settings_with_removed_keys_still_load() {
        // `agent.toolkit` / `agent.toolkit_groups` were removed (they never
        // gated tool exposure); old settings files carrying them — in the
        // main agent and in sub-agent profiles — must load unchanged.
        let text = r#"{
            "version": 5,
            "agent": { "toolkit": false, "toolkit_groups": ["git"] },
            "sub_agents": [{
                "id": "worker", "name": "Worker",
                "agent": { "toolkit": true, "toolkit_groups": [] }
            }]
        }"#;
        let prefs: Preferences = serde_json::from_str(text).expect("removed keys are ignored");
        assert_eq!(prefs.sub_agents.len(), 1);
        prefs.validate().expect("legacy settings validate");
    }

    #[test]
    fn ai_config_defaults_and_old_settings_parse() {
        // Settings written before `agent.ai` existed load with the
        // balanced defaults.
        let prefs: Preferences =
            serde_json::from_str(r#"{"version":5,"agent":{"backend":"builtin"}}"#).unwrap();
        assert_eq!(prefs.agent.ai, AiConfig::default());
        assert_eq!(prefs.agent.ai.autonomy.preset, AutonomyPreset::Balanced);
        prefs.validate().unwrap();
        // Round-trip keeps explicit policy.
        let mut ai = AiConfig::default();
        ai.apply_autonomy_preset(AutonomyPreset::Cautious);
        ai.mcp.toggle_server("fs");
        ai.mcp.cycle_ceiling("fs");
        ai.a2a.peers.push(A2aPeerConfig {
            id: "peer1".into(),
            name: "Peer One".into(),
            endpoint: "https://example.invalid/a2a".into(),
            ..Default::default()
        });
        let text = serde_json::to_string(&ai).unwrap();
        let back: AiConfig = serde_json::from_str(&text).unwrap();
        assert_eq!(back, ai);
        back.validate().unwrap();
    }

    #[test]
    fn autonomy_presets_and_routing_caps() {
        use crate::core::research::{AutonomyLevel, TaskFeatures};
        let wide = TaskFeatures {
            irreversible: true,
            ..Default::default()
        };
        let mut ai = AiConfig::default();
        assert_eq!(
            ai.autonomy.route(&wide).level,
            AutonomyLevel::MultiTrajectory
        );
        ai.apply_autonomy_preset(AutonomyPreset::Cautious);
        assert_eq!(ai.autonomy.mode, AutonomyMode::AgentlessFirst);
        assert_eq!(ai.autonomy.route(&wide).level, AutonomyLevel::Agentless);
        assert_eq!(ai.trajectory.max_patch_oscillations, 2);
        ai.apply_autonomy_preset(AutonomyPreset::Autonomous);
        let trivial = TaskFeatures {
            implicated_files: 1,
            localization_confidence: 1.0,
            requirements_complete: true,
            ..Default::default()
        };
        assert_eq!(
            ai.autonomy.route(&trivial).level,
            AutonomyLevel::SingleAgent
        );
    }

    #[test]
    fn verification_portfolio_gates_patch_proof() {
        use crate::core::research::{PatchProof, VerificationKind, VerificationResult};
        let mut cfg = VerificationConfig::default();
        cfg.apply_preset(VerificationPreset::Light);
        let proof = PatchProof {
            requirement: "fix".into(),
            results: vec![
                VerificationResult {
                    kind: VerificationKind::RegressionTests,
                    passed: true,
                    detail: "ok".into(),
                },
                VerificationResult {
                    kind: VerificationKind::SelfReview,
                    passed: true,
                    detail: "looks fine".into(),
                },
            ],
            ..Default::default()
        };
        cfg.assess(&proof).unwrap();
        cfg.apply_preset(VerificationPreset::Strict);
        assert!(cfg.assess(&proof).unwrap_err().contains("missing"));
        // Self-review alone never passes, even at light.
        cfg.apply_preset(VerificationPreset::Light);
        let self_only = PatchProof {
            results: vec![VerificationResult {
                kind: VerificationKind::SelfReview,
                passed: true,
                detail: "trust me".into(),
            }],
            ..Default::default()
        };
        assert!(cfg.assess(&self_only).is_err());
    }

    #[test]
    fn budget_presets_exceeded_and_narrowing() {
        let mut ai = AiConfig::default();
        ai.budget.apply_preset(BudgetPreset::Frugal);
        assert_eq!(ai.budget.exceeded(200_001, 0, 0), Some("token budget"));
        assert_eq!(ai.budget.exceeded(0, 0, 601), Some("wall-time budget"));
        assert_eq!(ai.budget.agent_budget().max_cost_cents, 100);
        // Child cannot widen parent caps or drop verification.
        let mut parent = AiConfig::default();
        parent.budget.apply_preset(BudgetPreset::Frugal);
        parent.verification.apply_preset(VerificationPreset::Strict);
        let mut child = AiConfig::default();
        child.budget.apply_preset(BudgetPreset::Uncapped);
        child.verification.apply_preset(VerificationPreset::Light);
        let narrowed = child.narrowed_by(&parent);
        assert_eq!(narrowed.budget.max_tokens, 200_000);
        assert!(narrowed.verification.hidden_tests);
        assert!(narrowed.verification.min_confidence >= 0.85);
        assert!(!narrowed.a2a.contract.allow_subdelegation);
    }

    #[test]
    fn mcp_policy_persists_and_overlays_hub() {
        use crate::core::mcp_hub::{Hub, McpServerView, Transport};
        let mut mcp = McpConfig::default();
        assert!(mcp.server_enabled("fs"));
        assert!(!mcp.toggle_server("fs"));
        assert!(!mcp.toggle_tool("fs", "write_file"));
        assert_eq!(mcp.cycle_ceiling("fs"), AuthorityCeiling::Delegate);
        assert_eq!(mcp.cycle_sampling_budget("fs"), Some(100));
        assert_eq!(mcp.sampling_budget_for("fs"), 100);
        assert_eq!(mcp.sampling_budget_for("other"), 0);
        let mut hub = Hub::new(vec![McpServerView::new(
            "fs",
            Transport::Stdio {
                command: "mcp-fs".into(),
            },
        )]);
        mcp.apply_to_hub(&mut hub);
        assert!(!hub.servers[0].enabled);
        assert_eq!(hub.servers[0].disabled_tools, vec!["write_file"]);
        let policy = mcp.sampling_policy();
        assert!(policy.require_approval);
        assert_eq!(policy.per_server_budget_cents, 0);
    }

    #[test]
    fn a2a_contract_defaults_stamp_contracts() {
        let mut a2a = A2aConfig::default();
        let contract = a2a.new_contract("c1", "worker", "do the thing");
        assert_eq!(contract.budget.max_tokens, 500_000);
        assert!(
            contract
                .verification_criteria
                .iter()
                .any(|c| c.contains("no subdelegation"))
        );
        a2a.peers.push(A2aPeerConfig {
            id: "p".into(),
            endpoint: "ftp://nope".into(),
            ..Default::default()
        });
        assert!(a2a.validate().is_err());
    }

    #[test]
    fn ai_rows_cycle_every_setting() {
        let mut ai = AiConfig::default();
        let rows = ai.rows();
        assert!(rows.len() >= 25);
        for row in &rows {
            assert!(ai.cycle(row.id), "row {} must cycle", row.id);
        }
        assert!(!ai.cycle("no_such_setting"));
        ai.validate().unwrap();
        // Raw-knob edits flip presets to custom.
        let mut ai = AiConfig::default();
        ai.cycle("verify_hidden");
        assert_eq!(ai.verification.preset, VerificationPreset::Custom);
        assert!(ai.verification.hidden_tests);
        ai.cycle("budget_tokens");
        assert_eq!(ai.budget.preset, BudgetPreset::Custom);
    }

    #[test]
    fn trajectory_thresholds_are_policy() {
        use crate::core::research::{TrajectoryAction, TrajectoryMonitor};
        let mut monitor = TrajectoryMonitor::default();
        monitor.record_patch(1);
        monitor.record_patch(2);
        monitor.record_patch(1);
        assert_eq!(monitor.patch_oscillations, 1);
        let strict = TrajectoryConfig {
            max_patch_oscillations: 1,
            ..Default::default()
        };
        assert_eq!(strict.action(&monitor, 0.0), TrajectoryAction::Stop);
        let off = TrajectoryConfig {
            enabled: false,
            ..strict
        };
        assert_eq!(off.action(&monitor, 0.0), TrajectoryAction::Continue);
    }
}
