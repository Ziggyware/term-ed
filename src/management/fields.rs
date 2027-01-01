//! Settings field registries: agent and global rows, allowlist, coverage paths.

use super::*;

#[derive(Clone, Copy)]
pub(crate) enum Field {
    Backend,
    Command,
    Provider,
    Model,
    Endpoint,
    LocalEndpoint,
    ApiKeyEnv,
    Instructions,
    MaxSteps,
    ReadOnly,
    Commands,
    AutoAllowThreshold,
    BlockThreshold,
    ShellCommand,
    PythonCommand,
    JevUrl,
    Plugins,
    AllowedPlugins,
    DeniedPlugins,
    Skills,
    SubAgents,
    MaxDelegations,
    Timeout,
    MaxDepth,
    Concurrency,
    StallTimeout,
    GeneratedTools,
    OutputTokens,
    AutoContext,
    EmbeddingModel,
    OnnxPreset,
    OnnxProviders,
    OnnxDeviceId,
    OnnxPrecision,
    OnnxThreads,
    OnnxInterThreads,
    OnnxGraphOptimization,
    OnnxOptimizedCache,
    OnnxEpContextCache,
    OnnxAllowSpinning,
    OnnxSpinDuration,
    OnnxThreadAffinity,
    OnnxMemoryPattern,
    OnnxCpuArena,
    OnnxDenormalAsZero,
    OnnxPrepacking,
    OnnxDeterministic,
    OnnxProfiling,
    OnnxWarmup,
    OnnxContext,
    OnnxChunkedPrefill,
    OnnxPrefixCache,
    OnnxPrefixCacheEntries,
    OnnxPrefixCacheMb,
    OnnxTemperature,
    OnnxTopP,
    OnnxTopK,
    OnnxMinP,
    OnnxRepetitionPenalty,
    OnnxFrequencyPenalty,
    OnnxPresencePenalty,
    OnnxSeed,
    OnnxDraftModel,
    OnnxSpeculativeTokens,
    EmbeddingPooling,
    EmbeddingQueryPrefix,
    EmbeddingPassagePrefix,
    EmbeddingDimensions,
    EmbeddingBatchTokens,
    EmbeddingMaxLength,
    RerankModel,
    OnnxAdminHacks,
    OnnxLockWeights,
    OnnxLargePages,
    OnnxMmapWeights,
    OnnxSharedMemoryIpc,
    OnnxPCorePinning,
    OnnxPriorityBoost,
    OnnxTimerResolution,
    OnnxNumaAware,
    OnnxGpuPinnedMemory,
    OnnxPrefetch,
    OnnxProtectIndexAndCache,
    OnnxMaxLockedMb,
    RetrievalHybrid,
    RetrievalMmrLambda,
    RetrievalPersistIndex,
    RetrievalChunkBytes,
    RetrievalChunkOverlapLines,
    RetrievalMinScore,
    RetrievalMaxHitsPerFile,
    RetrievalAgentContext,
    RetrievalAgentContextBytes,
}

/// Every agent configuration leaf, in display order, with the settings-JSON
/// path it edits. This registry is the single source of truth for the
/// settings UI: the coverage test walks the serialized `Preferences` tree
/// and fails if any leaf has no row here (or in `GLOBAL_FIELDS`).
pub(super) const FIELDS: &[(Field, &str, &str)] = &[
    (Field::Backend, "Backend", "agent.backend"),
    (Field::Command, "Custom ACP command", "agent.command"),
    (Field::Provider, "Built-in provider", "agent.provider"),
    (Field::Model, "Model", "agent.model"),
    (Field::Endpoint, "API base URL", "agent.endpoint"),
    (
        Field::LocalEndpoint,
        "Local ONNX endpoint",
        "agent.local_endpoint",
    ),
    (
        Field::ApiKeyEnv,
        "API key environment variable",
        "agent.api_key_env",
    ),
    (Field::Instructions, "Instructions", "agent.instructions"),
    (Field::MaxSteps, "Step budget", "agent.max_steps"),
    (Field::ReadOnly, "Read-only", "agent.read_only"),
    (Field::Commands, "Command permissions", "agent.commands"),
    (
        Field::AutoAllowThreshold,
        "Auto-allow risk threshold",
        "agent.auto_allow_threshold",
    ),
    (
        Field::BlockThreshold,
        "Block risk threshold",
        "agent.block_threshold",
    ),
    (Field::ShellCommand, "Shell command", "agent.shell_command"),
    (
        Field::PythonCommand,
        "Python command",
        "agent.python_command",
    ),
    (Field::JevUrl, "Jev endpoint", "agent.jev_url"),
    (Field::Plugins, "AI plugin tools", "agent.plugins"),
    (
        Field::AllowedPlugins,
        "Plugin allowlist",
        "agent.allowed_plugins",
    ),
    (
        Field::DeniedPlugins,
        "Plugin denylist",
        "agent.denied_plugins",
    ),
    (Field::Skills, "Attached skills", "agent.skills"),
    (Field::SubAgents, "Sub-agent delegation", "agent.sub_agents"),
    (
        Field::MaxDelegations,
        "Delegations per turn",
        "agent.max_delegations",
    ),
    (
        Field::Timeout,
        "Task timeout (seconds)",
        "agent.task_timeout_secs",
    ),
    (
        Field::MaxDepth,
        "Maximum agent depth",
        "agent.max_agent_depth",
    ),
    (
        Field::Concurrency,
        "Concurrent tasks",
        "agent.max_concurrent_tasks",
    ),
    (
        Field::StallTimeout,
        "Overwatch stall timeout (seconds)",
        "agent.stall_timeout_secs",
    ),
    (
        Field::GeneratedTools,
        "Pure generated functions",
        "agent.generated_tools",
    ),
    (
        Field::OutputTokens,
        "Model output token budget",
        "agent.max_output_tokens",
    ),
    (
        Field::AutoContext,
        "Attach editor context",
        "agent.auto_context",
    ),
    (
        Field::EmbeddingModel,
        "Embedding model",
        "agent.embedding_model",
    ),
    (
        Field::OnnxPreset,
        "ONNX runtime mode (preset)",
        "agent.onnx.preset",
    ),
    (
        Field::OnnxProviders,
        "ONNX execution providers",
        "agent.onnx.execution_providers",
    ),
    (
        Field::OnnxDeviceId,
        "ONNX device ID",
        "agent.onnx.device_id",
    ),
    (
        Field::OnnxPrecision,
        "ONNX precision / variant",
        "agent.onnx.precision",
    ),
    (
        Field::OnnxThreads,
        "ONNX intra-op threads",
        "agent.onnx.intra_threads",
    ),
    (
        Field::OnnxInterThreads,
        "ONNX inter-op threads",
        "agent.onnx.inter_threads",
    ),
    (
        Field::OnnxGraphOptimization,
        "ONNX graph optimization",
        "agent.onnx.graph_optimization",
    ),
    (
        Field::OnnxOptimizedCache,
        "ONNX optimized-graph cache",
        "agent.onnx.optimized_cache",
    ),
    (
        Field::OnnxEpContextCache,
        "ONNX EP context cache",
        "agent.onnx.ep_context_cache",
    ),
    (
        Field::OnnxAllowSpinning,
        "ONNX thread spinning",
        "agent.onnx.allow_spinning",
    ),
    (
        Field::OnnxSpinDuration,
        "ONNX spin duration (µs)",
        "agent.onnx.spin_duration_us",
    ),
    (
        Field::OnnxThreadAffinity,
        "ONNX thread affinity",
        "agent.onnx.thread_affinity",
    ),
    (
        Field::OnnxMemoryPattern,
        "ONNX memory pattern",
        "agent.onnx.memory_pattern",
    ),
    (
        Field::OnnxCpuArena,
        "ONNX CPU arena",
        "agent.onnx.cpu_arena",
    ),
    (
        Field::OnnxDenormalAsZero,
        "ONNX denormals as zero",
        "agent.onnx.denormal_as_zero",
    ),
    (
        Field::OnnxPrepacking,
        "ONNX weight prepacking",
        "agent.onnx.prepacking",
    ),
    (
        Field::OnnxDeterministic,
        "ONNX deterministic compute",
        "agent.onnx.deterministic",
    ),
    (
        Field::OnnxProfiling,
        "ONNX profiling path",
        "agent.onnx.profiling",
    ),
    (
        Field::OnnxWarmup,
        "ONNX warmup inference",
        "agent.onnx.warmup",
    ),
    (
        Field::OnnxContext,
        "ONNX context length",
        "agent.onnx.context_length",
    ),
    (
        Field::OnnxChunkedPrefill,
        "ONNX chunked prefill tokens",
        "agent.onnx.chunked_prefill_tokens",
    ),
    (
        Field::OnnxPrefixCache,
        "ONNX prefix KV cache",
        "agent.onnx.prefix_cache",
    ),
    (
        Field::OnnxPrefixCacheEntries,
        "ONNX prefix cache entries",
        "agent.onnx.prefix_cache_entries",
    ),
    (
        Field::OnnxPrefixCacheMb,
        "ONNX prefix cache size (MiB)",
        "agent.onnx.prefix_cache_mb",
    ),
    (
        Field::OnnxTemperature,
        "Local temperature",
        "agent.onnx.temperature",
    ),
    (Field::OnnxTopP, "Local top-p", "agent.onnx.top_p"),
    (Field::OnnxTopK, "Local top-k", "agent.onnx.top_k"),
    (Field::OnnxMinP, "Local min-p", "agent.onnx.min_p"),
    (
        Field::OnnxRepetitionPenalty,
        "Local repetition penalty",
        "agent.onnx.repetition_penalty",
    ),
    (
        Field::OnnxFrequencyPenalty,
        "Local frequency penalty",
        "agent.onnx.frequency_penalty",
    ),
    (
        Field::OnnxPresencePenalty,
        "Local presence penalty",
        "agent.onnx.presence_penalty",
    ),
    (Field::OnnxSeed, "Local sampling seed", "agent.onnx.seed"),
    (
        Field::OnnxDraftModel,
        "ONNX draft model (speculative)",
        "agent.onnx.draft_model",
    ),
    (
        Field::OnnxSpeculativeTokens,
        "ONNX speculative tokens",
        "agent.onnx.speculative_tokens",
    ),
    (
        Field::EmbeddingPooling,
        "Embedding pooling",
        "agent.onnx.embedding_pooling",
    ),
    (
        Field::EmbeddingQueryPrefix,
        "Embedding query prefix",
        "agent.onnx.embedding_query_prefix",
    ),
    (
        Field::EmbeddingPassagePrefix,
        "Embedding passage prefix",
        "agent.onnx.embedding_passage_prefix",
    ),
    (
        Field::EmbeddingDimensions,
        "Embedding dimensions",
        "agent.onnx.embedding_dimensions",
    ),
    (
        Field::EmbeddingBatchTokens,
        "Embedding batch tokens",
        "agent.onnx.embedding_batch_tokens",
    ),
    (
        Field::EmbeddingMaxLength,
        "Embedding max length",
        "agent.onnx.embedding_max_length",
    ),
    (
        Field::RerankModel,
        "Rerank model",
        "agent.onnx.rerank_model",
    ),
    (
        Field::OnnxAdminHacks,
        "ONNX admin memory hacks (opt-in)",
        "agent.onnx.memory.admin_opt_in",
    ),
    (
        Field::OnnxLockWeights,
        "Memory: lock weights",
        "agent.onnx.memory.lock_weights",
    ),
    (
        Field::OnnxLargePages,
        "Memory: large pages",
        "agent.onnx.memory.large_pages",
    ),
    (
        Field::OnnxMmapWeights,
        "Memory: mmap weights",
        "agent.onnx.memory.mmap_weights",
    ),
    (
        Field::OnnxSharedMemoryIpc,
        "ONNX shared-memory IPC",
        "agent.onnx.memory.shared_memory_ipc",
    ),
    (
        Field::OnnxPCorePinning,
        "Memory: P-core pinning",
        "agent.onnx.memory.p_core_pinning",
    ),
    (
        Field::OnnxPriorityBoost,
        "Memory: priority boost",
        "agent.onnx.memory.priority_boost",
    ),
    (
        Field::OnnxTimerResolution,
        "Memory: timer resolution (ms)",
        "agent.onnx.memory.timer_resolution_ms",
    ),
    (
        Field::OnnxNumaAware,
        "Memory: NUMA aware",
        "agent.onnx.memory.numa_aware",
    ),
    (
        Field::OnnxGpuPinnedMemory,
        "Memory: GPU pinned memory",
        "agent.onnx.memory.gpu_pinned_memory",
    ),
    (
        Field::OnnxPrefetch,
        "Memory: prefetch weights",
        "agent.onnx.memory.prefetch",
    ),
    (
        Field::OnnxProtectIndexAndCache,
        "Memory: protect index and cache",
        "agent.onnx.memory.protect_index_and_cache",
    ),
    (
        Field::OnnxMaxLockedMb,
        "Memory: max locked (MiB)",
        "agent.onnx.memory.max_locked_mb",
    ),
    (
        Field::RetrievalHybrid,
        "Hybrid retrieval (BM25 + vectors)",
        "agent.retrieval.hybrid",
    ),
    (
        Field::RetrievalMmrLambda,
        "Retrieval MMR lambda",
        "agent.retrieval.mmr_lambda",
    ),
    (
        Field::RetrievalPersistIndex,
        "Retrieval: persist index",
        "agent.retrieval.persist_index",
    ),
    (
        Field::RetrievalChunkBytes,
        "Retrieval chunk bytes",
        "agent.retrieval.chunk_bytes",
    ),
    (
        Field::RetrievalChunkOverlapLines,
        "Retrieval chunk overlap lines",
        "agent.retrieval.chunk_overlap_lines",
    ),
    (
        Field::RetrievalMinScore,
        "Retrieval minimum score",
        "agent.retrieval.min_score",
    ),
    (
        Field::RetrievalMaxHitsPerFile,
        "Retrieval max hits per file",
        "agent.retrieval.max_hits_per_file",
    ),
    (
        Field::RetrievalAgentContext,
        "Retrieved context in prompts",
        "agent.retrieval.agent_context",
    ),
    (
        Field::RetrievalAgentContextBytes,
        "Retrieved context budget (bytes)",
        "agent.retrieval.agent_context_bytes",
    ),
];

/// Configuration that is not per-agent: editor, search, skills, unattended
/// fixes and services. Same registry contract as `FIELDS`; rows render in
/// the top-level Settings menu and never write into a sub-agent profile.
#[derive(Clone, Copy)]
pub(crate) enum GlobalField {
    Theme,
    Minimap,
    Whitespace,
    IndentGuides,
    LineNumbers,
    WordWrap,
    Toolbar,
    NerdFont,
    Mobile,
    Truecolor,
    DpiScale,
    ImageProtocol,
    CellPixels,
    SearchMaxResults,
    SearchIgnoreBinary,
    DisabledSkills,
    AutofixEnabled,
    AutofixApplyHighConfidence,
    AutofixMaxFileBytes,
    AutofixMaxProposals,
    AguiPort,
    IntelEnabled,
    IntelServers,
    IntelCompletionAuto,
    IntelTriggerChars,
    IntelMaxItems,
    IntelSnippets,
    IntelHover,
    IntelDiagnostics,
    IntelDiagUnderline,
    IntelDiagGutter,
    IntelInlayHints,
    IntelSemanticTokens,
    IntelSignatureHelp,
    IntelFormatOnSave,
    IntelRustAllFeatures,
    IntelRustFeatures,
    IntelRustCheck,
    IntelRustProcMacro,
    IntelRustAutoimport,
    IntelRustPostfix,
    IntelCargoCompletion,
    IntelCargoTtl,
    RestoreSession,
    AutosaveFocusLoss,
    MouseWheelLines,
    AiMenus,
    AiMenuCap,
    StickyScroll,
    LudicrousEnabled,
    LudicrousDisabled,
    LudicrousGhost,
    LudicrousSovereigntyLog,
}

pub(super) const GLOBAL_FIELDS: &[(GlobalField, &str, &str)] = &[
    (GlobalField::Theme, "Color theme", "editor.theme"),
    (GlobalField::Minimap, "Minimap", "editor.minimap"),
    (
        GlobalField::Whitespace,
        "Render whitespace",
        "editor.whitespace",
    ),
    (
        GlobalField::IndentGuides,
        "Indent guides",
        "editor.indent_guides",
    ),
    (
        GlobalField::LineNumbers,
        "Line numbers",
        "editor.line_numbers",
    ),
    (GlobalField::WordWrap, "Word wrap", "editor.word_wrap"),
    (GlobalField::Toolbar, "Touch toolbar", "editor.toolbar"),
    (GlobalField::NerdFont, "Nerd Font icons", "editor.nerd_font"),
    (
        GlobalField::Mobile,
        "Mobile (compact) layout",
        "editor.mobile",
    ),
    (
        GlobalField::Truecolor,
        "Truecolor (24-bit)",
        "editor.truecolor",
    ),
    (GlobalField::DpiScale, "Image DPI scale", "editor.dpi_scale"),
    (
        GlobalField::ImageProtocol,
        "Image protocol",
        "editor.image_protocol",
    ),
    (
        GlobalField::CellPixels,
        "Cell pixels (WxH)",
        "editor.cell_pixels",
    ),
    (
        GlobalField::SearchMaxResults,
        "Search result limit",
        "search.max_results",
    ),
    (
        GlobalField::SearchIgnoreBinary,
        "Search: skip binary files",
        "search.ignore_binary",
    ),
    (
        GlobalField::DisabledSkills,
        "Disabled skills",
        "disabled_skills",
    ),
    (
        GlobalField::AutofixEnabled,
        "Unattended fixes",
        "autofix.enabled",
    ),
    (
        GlobalField::AutofixApplyHighConfidence,
        "Unattended: apply high-confidence",
        "autofix.apply_high_confidence",
    ),
    (
        GlobalField::AutofixMaxFileBytes,
        "Unattended: max file bytes",
        "autofix.max_file_bytes",
    ),
    (
        GlobalField::AutofixMaxProposals,
        "Unattended: max proposals",
        "autofix.max_proposals",
    ),
    (GlobalField::AguiPort, "AG-UI server port", "agui_port"),
    (
        GlobalField::IntelEnabled,
        "IntelliSense (LSP)",
        "intellisense.enabled",
    ),
    (
        GlobalField::IntelServers,
        "IntelliSense server commands",
        "intellisense.servers",
    ),
    (
        GlobalField::IntelCompletionAuto,
        "Completion: auto-trigger",
        "intellisense.completion_auto_trigger",
    ),
    (
        GlobalField::IntelTriggerChars,
        "Completion trigger characters",
        "intellisense.completion_trigger_chars",
    ),
    (
        GlobalField::IntelMaxItems,
        "Completion max items",
        "intellisense.completion_max_items",
    ),
    (
        GlobalField::IntelSnippets,
        "Completion snippets",
        "intellisense.completion_snippets",
    ),
    (
        GlobalField::IntelHover,
        "Hover documentation",
        "intellisense.hover",
    ),
    (
        GlobalField::IntelDiagnostics,
        "Diagnostics",
        "intellisense.diagnostics",
    ),
    (
        GlobalField::IntelDiagUnderline,
        "Diagnostics underline",
        "intellisense.diagnostics_underline",
    ),
    (
        GlobalField::IntelDiagGutter,
        "Diagnostics gutter signs",
        "intellisense.diagnostics_gutter",
    ),
    (
        GlobalField::IntelInlayHints,
        "Inlay hints",
        "intellisense.inlay_hints",
    ),
    (
        GlobalField::IntelSemanticTokens,
        "Semantic tokens",
        "intellisense.semantic_tokens",
    ),
    (
        GlobalField::IntelSignatureHelp,
        "Signature help",
        "intellisense.signature_help",
    ),
    (
        GlobalField::IntelFormatOnSave,
        "Format on save",
        "intellisense.format_on_save",
    ),
    (
        GlobalField::IntelRustAllFeatures,
        "Rust: all Cargo features",
        "intellisense.rust_all_features",
    ),
    (
        GlobalField::IntelRustFeatures,
        "Rust: Cargo features",
        "intellisense.rust_features",
    ),
    (
        GlobalField::IntelRustCheck,
        "Rust: check command",
        "intellisense.rust_check",
    ),
    (
        GlobalField::IntelRustProcMacro,
        "Rust: proc macros",
        "intellisense.rust_proc_macro",
    ),
    (
        GlobalField::IntelRustAutoimport,
        "Rust: completion auto-import",
        "intellisense.rust_autoimport",
    ),
    (
        GlobalField::IntelRustPostfix,
        "Rust: postfix completion",
        "intellisense.rust_postfix",
    ),
    (
        GlobalField::IntelCargoCompletion,
        "Cargo.toml completion",
        "intellisense.cargo_completion",
    ),
    (
        GlobalField::IntelCargoTtl,
        "Cargo index cache TTL (hours)",
        "intellisense.cargo_index_ttl_hours",
    ),
    (
        GlobalField::RestoreSession,
        "Restore last session",
        "editor.restore_session",
    ),
    (
        GlobalField::AutosaveFocusLoss,
        "Autosave on focus loss",
        "editor.autosave_on_focus_loss",
    ),
    (
        GlobalField::MouseWheelLines,
        "Mouse wheel lines",
        "editor.mouse_wheel_lines",
    ),
    (
        GlobalField::AiMenus,
        "Invented AI menu entries",
        "editor.ai_menus",
    ),
    (
        GlobalField::AiMenuCap,
        "Invented AI entries per menu",
        "editor.ai_menu_cap",
    ),
    (
        GlobalField::StickyScroll,
        "Sticky scroll",
        "editor.sticky_scroll",
    ),
    (
        GlobalField::LudicrousEnabled,
        "Ludicrous AI features (L-01..L-20)",
        "ludicrous.enabled",
    ),
    (
        GlobalField::LudicrousDisabled,
        "Ludicrous: disabled feature ids",
        "ludicrous.disabled",
    ),
    (
        GlobalField::LudicrousGhost,
        "Ludicrous: ghost completions",
        "ludicrous.ghost_completions",
    ),
    (
        GlobalField::LudicrousSovereigntyLog,
        "Ludicrous: sovereignty log",
        "ludicrous.sovereignty_log",
    ),
];

/// Settings-JSON leaf paths with no in-app editor, each with the reason.
/// The coverage test asserts every serialized leaf is either registered
/// above (agent rows also cover `sub_agents[].agent.*`) or listed here.
pub const CONFIG_UI_ALLOWLIST: &[(&str, &str)] = &[
    (
        "version",
        "settings schema version, written by migration; editing it would corrupt upgrades",
    ),
    (
        "agent.inherited_instructions",
        "runtime-only ancestor rules derived during delegation (serde-skipped, never persisted); editing them would widen a worker beyond its parent",
    ),
    (
        "sub_agents[].id",
        "profile identity chosen at creation (New Sub-agent) and used as the delegation key; rename via Name instead",
    ),
    (
        "avant.enabled",
        "avant-garde suite master switch (AV-01..AV-20); edited in settings.json — see docs/avant-garde.md",
    ),
    (
        "avant.disabled",
        "per-feature AV-NN ids switched off individually; edited in settings.json — see docs/avant-garde.md",
    ),
];

/// Every settings-JSON leaf path editable in the management UI, from the
/// real registries plus the sub-agent profile header rows (enabled, name,
/// description). Used by the configuration-coverage test.
pub fn registered_config_paths() -> Vec<&'static str> {
    FIELDS
        .iter()
        .map(|&(_, _, path)| path)
        .chain(GLOBAL_FIELDS.iter().map(|&(_, _, path)| path))
        .chain([
            "sub_agents[].enabled",
            "sub_agents[].name",
            "sub_agents[].description",
        ])
        .collect()
}
