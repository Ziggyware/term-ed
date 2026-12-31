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
/// calls them, so the suite ships enabled with sensible budgets;
/// hosts consult this config before applying any avant-garde
/// behaviour, and individual features can be turned off by id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AvantConfig {
    /// Master switch for the whole suite.
    pub enabled: bool,
    /// Feature ids (`"AV-01"`..`"AV-83"`) turned off individually.
    pub disabled: Vec<String>,
    /// Futures entered in the AV-01 tournament when no AV-06 slider
    /// posture overrides it. Bounded 1..=8.
    pub speculation_branches: usize,
    /// Idle seconds before an AV-05 dreaming pass may run.
    pub dream_idle_secs: u64,
    /// Honour battery/thermal limits for deferrable work (AV-16).
    pub energy_guard: bool,
}

impl Default for AvantConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            disabled: Vec::new(),
            speculation_branches: 3,
            dream_idle_secs: 120,
            energy_guard: true,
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
    /// Routing posture for cost/latency decisions:
    /// `local-first`, `balanced` or `quality-first`.
    pub routing: String,
    /// Per-task budget cap in US cents for custom-model routing;
    /// 0 = no cap. Default 100 ($1.00).
    pub budget_cents: u64,
    /// Parallel timelines for counterfactual branching (2..=4).
    pub max_timelines: usize,
    /// Memory Palace entries decay to zero weight over this many days.
    pub memory_decay_days: u64,
    /// Ghost-completion (telepathy) suggestions enabled.
    pub ghost_completions: bool,
    /// Log every ludicrous-feature invocation to the sovereignty log.
    pub sovereignty_log: bool,
    /// Self-healing build loop bound (1..=5 attempts).
    pub heal_attempts: usize,
}

impl Default for LudicrousConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            disabled: Vec::new(),
            routing: "balanced".into(),
            budget_cents: 100,
            max_timelines: 3,
            memory_decay_days: 90,
            ghost_completions: true,
            sovereignty_log: true,
            heal_attempts: 3,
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
        if !(1..=8).contains(&self.avant.speculation_branches) {
            bail!("Avant-garde speculation branches must be between 1 and 8");
        }
        if self.avant.dream_idle_secs > 86_400 {
            bail!("Avant-garde dream idle threshold must be at most 86400 seconds");
        }
        for id in &self.avant.disabled {
            if crate::avant::by_id(id).is_none() {
                bail!("Unknown avant-garde feature id {id:?} (expected AV-01..AV-83)");
            }
        }
        if !matches!(
            self.ludicrous.routing.trim().to_ascii_lowercase().as_str(),
            "local-first" | "balanced" | "quality-first"
        ) {
            bail!("Ludicrous routing must be local-first, balanced or quality-first");
        }
        if !(2..=4).contains(&self.ludicrous.max_timelines) {
            bail!("Ludicrous max_timelines must be between 2 and 4");
        }
        if !(1..=5).contains(&self.ludicrous.heal_attempts) {
            bail!("Ludicrous heal_attempts must be between 1 and 5");
        }
        if self.ludicrous.memory_decay_days > 3650 {
            bail!("Ludicrous memory_decay_days must be at most 3650");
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
}
