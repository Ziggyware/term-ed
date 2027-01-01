//! ONNX runtime configuration and presets.
#[allow(unused_imports)]
use super::*;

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


#[cfg(test)]
mod tests {
    use super::super::*;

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
}
