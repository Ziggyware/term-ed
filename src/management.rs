//! Keyboard/touch-accessible settings, plugin, sub-agent and skill menus.
//! Menus reuse the editor's searchable palette rather than introducing a
//! second navigation/input system.
use crate::app::{App, PaletteMode, ToastKind};
use crate::config::{self, AgentConfig, CommandPolicy, Preferences, SubAgentConfig};
use anyhow::{Result, bail};
use std::path::PathBuf;

#[derive(Default)]
pub struct Management {
    pub plugin: Option<usize>,
    pub sub_agent: Option<String>,
    pub skill: Option<String>,
    pub edit: Option<Edit>,
    pub load_error: Option<String>,
    /// The symbol the context menu was opened on, if any.
    pub word: Option<crate::code_intel::Word>,
    /// Commands listed by the context menu, in row order.
    pub context_commands: Vec<crate::commands::Command>,
    /// Locations shown by "Find All References".
    pub locations: Vec<crate::code_intel::Location>,
    /// Description of what the context menu was opened on.
    pub context_title: String,
    /// The latest unattended-agent review, kept so accepting a row can apply
    /// the exact proposal it was generated from.
    pub review: crate::autofix::Report,
    /// Open settings dropdown, if any.
    pub picker: Option<PickerState>,
}

/// One Backends & Services row. Label, value, description and action id
/// live in a single struct so the rendered description and the dispatched
/// action can never drift apart by position.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BackendRowId {
    Back,
    Jev,
    Mcp,
    Embeddings,
    Unattended,
}

pub struct BackendRow {
    pub id: BackendRowId,
    pub label: String,
    pub description: String,
}

#[derive(Clone)]
pub struct Edit {
    pub title: String,
    pub hint: String,
    pub value: String,
    pub secret: bool,
    pub(crate) target: EditTarget,
}

#[derive(Clone)]
pub(crate) enum EditTarget {
    Main(Field),
    Sub(String, Field),
    SubName(String),
    SubDescription(String),
    CreateSub,
    CreateSkill,
    /// Rename the symbol under the caret (from the editor context menu).
    RenameSymbol {
        word: String,
        line: usize,
    },
    /// New file name prompt for the explorer (UE round 12).
    ExplorerNewFile {
        dir: PathBuf,
    },
    /// New folder name prompt for the explorer (UE round 12).
    ExplorerNewFolder {
        dir: PathBuf,
    },
    /// Rename prompt for an explorer entry (UE round 12).
    ExplorerRename {
        path: PathBuf,
    },
    Global(GlobalField),
    EmbeddingModel,
    /// Ludicrous AI feature input prompt (feature id L-01..L-20).
    Ludicrous(String),
    /// UE round 14 prompts.
    ScmCommit,
    ScmCreateBranch,
    MacroSaveLast,
    BreakpointCondition {
        path: String,
        line: usize,
    },
    /// UE round 15 prompts.
    DebugEvaluate,
    WorkspaceRename { old: String },
    DataTableQuery,
    DataTablePivot,
    MacroRepeat,
    ProfileSave,
    FoldToLevel,
    KeybindingRecord { keys: String },
    /// UE round 16 prompts.
    CollabComment,
    HttpAssertion,
    DebugWatchAdd,
    DebugConsoleInput,
    RemoteConnect,
}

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
const FIELDS: &[(Field, &str, &str)] = &[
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
    LudicrousRouting,
    LudicrousBudgetCents,
    LudicrousMaxTimelines,
    LudicrousMemoryDecayDays,
    LudicrousGhost,
    LudicrousSovereigntyLog,
    LudicrousHealAttempts,
}

const GLOBAL_FIELDS: &[(GlobalField, &str, &str)] = &[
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
        GlobalField::LudicrousRouting,
        "Ludicrous: routing posture",
        "ludicrous.routing",
    ),
    (
        GlobalField::LudicrousBudgetCents,
        "Ludicrous: per-task budget (cents)",
        "ludicrous.budget_cents",
    ),
    (
        GlobalField::LudicrousMaxTimelines,
        "Ludicrous: counterfactual timelines",
        "ludicrous.max_timelines",
    ),
    (
        GlobalField::LudicrousMemoryDecayDays,
        "Ludicrous: memory decay (days)",
        "ludicrous.memory_decay_days",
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
    (
        GlobalField::LudicrousHealAttempts,
        "Ludicrous: self-heal attempts",
        "ludicrous.heal_attempts",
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
    (
        "avant.speculation_branches",
        "default AV-01 futures per tournament (1-8); edited in settings.json — see docs/avant-garde.md",
    ),
    (
        "avant.dream_idle_secs",
        "idle threshold before an AV-05 dreaming pass may run; edited in settings.json — see docs/avant-garde.md",
    ),
    (
        "avant.energy_guard",
        "honour battery/thermal limits for deferrable work (AV-16); edited in settings.json — see docs/avant-garde.md",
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

fn global_value(field: GlobalField, prefs: &Preferences) -> String {
    match field {
        GlobalField::Theme => prefs.editor.theme.clone(),
        GlobalField::Minimap => on(prefs.editor.minimap).into(),
        GlobalField::Whitespace => on(prefs.editor.whitespace).into(),
        GlobalField::IndentGuides => on(prefs.editor.indent_guides).into(),
        GlobalField::LineNumbers => on(prefs.editor.line_numbers).into(),
        GlobalField::WordWrap => auto(prefs.editor.word_wrap).into(),
        GlobalField::Toolbar => auto(prefs.editor.toolbar).into(),
        GlobalField::NerdFont => on(prefs.editor.nerd_font).into(),
        GlobalField::Mobile => on(prefs.editor.mobile).into(),
        GlobalField::Truecolor => auto(prefs.editor.truecolor).into(),
        GlobalField::DpiScale => prefs.editor.dpi_scale.to_string(),
        GlobalField::ImageProtocol => prefs.editor.image_protocol.clone(),
        GlobalField::CellPixels => prefs.editor.cell_pixels.clone(),
        GlobalField::SearchMaxResults => prefs.search.max_results.to_string(),
        GlobalField::SearchIgnoreBinary => on(prefs.search.ignore_binary).into(),
        GlobalField::DisabledSkills => prefs.disabled_skills.join(", "),
        GlobalField::AutofixEnabled => on(prefs.autofix.enabled).into(),
        GlobalField::AutofixApplyHighConfidence => on(prefs.autofix.apply_high_confidence).into(),
        GlobalField::AutofixMaxFileBytes => prefs.autofix.max_file_bytes.to_string(),
        GlobalField::AutofixMaxProposals => prefs.autofix.max_proposals.to_string(),
        GlobalField::AguiPort => prefs.agui_port.map(|v| v.to_string()).unwrap_or_default(),
        GlobalField::IntelEnabled => on(prefs.intellisense.enabled).into(),
        GlobalField::IntelServers => prefs
            .intellisense
            .servers
            .iter()
            .map(|(lang, cmd)| format!("{lang}={cmd}"))
            .collect::<Vec<_>>()
            .join("; "),
        GlobalField::IntelCompletionAuto => on(prefs.intellisense.completion_auto_trigger).into(),
        GlobalField::IntelTriggerChars => prefs.intellisense.completion_trigger_chars.clone(),
        GlobalField::IntelMaxItems => prefs.intellisense.completion_max_items.to_string(),
        GlobalField::IntelSnippets => on(prefs.intellisense.completion_snippets).into(),
        GlobalField::IntelHover => on(prefs.intellisense.hover).into(),
        GlobalField::IntelDiagnostics => on(prefs.intellisense.diagnostics).into(),
        GlobalField::IntelDiagUnderline => on(prefs.intellisense.diagnostics_underline).into(),
        GlobalField::IntelDiagGutter => on(prefs.intellisense.diagnostics_gutter).into(),
        GlobalField::IntelInlayHints => on(prefs.intellisense.inlay_hints).into(),
        GlobalField::IntelSemanticTokens => on(prefs.intellisense.semantic_tokens).into(),
        GlobalField::IntelSignatureHelp => on(prefs.intellisense.signature_help).into(),
        GlobalField::IntelFormatOnSave => on(prefs.intellisense.format_on_save).into(),
        GlobalField::IntelRustAllFeatures => on(prefs.intellisense.rust_all_features).into(),
        GlobalField::IntelRustFeatures => prefs.intellisense.rust_features.join(", "),
        GlobalField::IntelRustCheck => prefs.intellisense.rust_check.clone(),
        GlobalField::IntelRustProcMacro => on(prefs.intellisense.rust_proc_macro).into(),
        GlobalField::IntelRustAutoimport => on(prefs.intellisense.rust_autoimport).into(),
        GlobalField::IntelRustPostfix => on(prefs.intellisense.rust_postfix).into(),
        GlobalField::IntelCargoCompletion => on(prefs.intellisense.cargo_completion).into(),
        GlobalField::IntelCargoTtl => prefs.intellisense.cargo_index_ttl_hours.to_string(),
        GlobalField::RestoreSession => on(prefs.editor.restore_session).into(),
        GlobalField::AutosaveFocusLoss => on(prefs.editor.autosave_on_focus_loss).into(),
        GlobalField::MouseWheelLines => prefs.editor.mouse_wheel_lines.to_string(),
        GlobalField::AiMenus => on(prefs.editor.ai_menus).into(),
        GlobalField::AiMenuCap => prefs.editor.ai_menu_cap.to_string(),
        GlobalField::StickyScroll => on(prefs.editor.sticky_scroll).into(),
        GlobalField::LudicrousEnabled => on(prefs.ludicrous.enabled).into(),
        GlobalField::LudicrousDisabled => prefs.ludicrous.disabled.join(", "),
        GlobalField::LudicrousRouting => prefs.ludicrous.routing.clone(),
        GlobalField::LudicrousBudgetCents => prefs.ludicrous.budget_cents.to_string(),
        GlobalField::LudicrousMaxTimelines => prefs.ludicrous.max_timelines.to_string(),
        GlobalField::LudicrousMemoryDecayDays => prefs.ludicrous.memory_decay_days.to_string(),
        GlobalField::LudicrousGhost => on(prefs.ludicrous.ghost_completions).into(),
        GlobalField::LudicrousSovereigntyLog => on(prefs.ludicrous.sovereignty_log).into(),
        GlobalField::LudicrousHealAttempts => prefs.ludicrous.heal_attempts.to_string(),
    }
}

fn global_hint(field: GlobalField) -> &'static str {
    match field {
        GlobalField::Theme => "Choose an editor theme (live preview)",
        GlobalField::Minimap => "Enter to change; saved for this user across folders",
        GlobalField::Whitespace => "Render whitespace glyphs in the editor",
        GlobalField::IndentGuides => "Vertical guides at each indentation level",
        GlobalField::LineNumbers => "Line numbers in the editor gutter",
        GlobalField::WordWrap => "Automatic = on in the compact/phone layout; Enter cycles",
        GlobalField::Toolbar => "Automatic = on in the compact/phone layout; Enter cycles",
        GlobalField::NerdFont => {
            "Nerd Font file icons; --nerd-font / TERMED_NERD_FONT also enable at startup"
        }
        GlobalField::Mobile => {
            "Always use the compact phone layout; --mobile / TERMED_MOBILE also enable at startup"
        }
        GlobalField::Truecolor => {
            "Automatic = detect from the terminal; TERMED_TRUECOLOR forces on; Enter cycles"
        }
        GlobalField::DpiScale => {
            "Supersampling for native image graphics, 1.0–4.0; --dpi / TERMED_DPI override"
        }
        GlobalField::ImageProtocol => {
            "auto, kitty, iterm2, quadrant or half-block; empty = auto. TERMED_IMAGE_PROTOCOL overrides"
        }
        GlobalField::CellPixels => {
            "Cell size override like 10x20; empty = detect. TERMED_CELL_PIXELS overrides"
        }
        GlobalField::SearchMaxResults => "Maximum find-in-files results, 1–100000",
        GlobalField::SearchIgnoreBinary => "Skip files containing NUL bytes in find-in-files",
        GlobalField::DisabledSkills => {
            "Comma-separated skill IDs never exposed to the AI; also toggled in the Skills menu"
        }
        GlobalField::AutofixEnabled => {
            "Background analysis for obvious problems; proposals need approval unless high-confidence apply is on"
        }
        GlobalField::AutofixApplyHighConfidence => {
            "Apply high-confidence unattended fixes without asking"
        }
        GlobalField::AutofixMaxFileBytes => "Refuse to analyse files larger than this many bytes",
        GlobalField::AutofixMaxProposals => "Stop after this many unattended-fix proposals",
        GlobalField::AguiPort => {
            "AG-UI streaming server port, started at launch; empty = off. --agui-port / TERMED_AGUI_PORT override; changes apply next launch"
        }
        GlobalField::IntelEnabled => {
            "Language-server completion, hover, diagnostics and navigation; missing servers fall back silently"
        }
        GlobalField::IntelServers => {
            "Per-language overrides like rust=rust-analyzer; python=pylsp — empty command disables that language"
        }
        GlobalField::IntelCompletionAuto => {
            "Open completion while typing trigger characters (Ctrl+Space always works)"
        }
        GlobalField::IntelTriggerChars => {
            "Characters that open completion, e.g. .: for Rust paths and methods"
        }
        GlobalField::IntelMaxItems => "Completion popup item cap, 1–1000",
        GlobalField::IntelSnippets => "Expand snippet completions with Tab through placeholders",
        GlobalField::IntelHover => "Hover popup (Ctrl+K Ctrl+I or mouse dwell)",
        GlobalField::IntelDiagnostics => {
            "Language-server diagnostics in the editor and problems list"
        }
        GlobalField::IntelDiagUnderline => "Underline diagnostic ranges in the editor",
        GlobalField::IntelDiagGutter => "Error/warning signs in the gutter",
        GlobalField::IntelInlayHints => "Inline type/parameter hints from the language server",
        GlobalField::IntelSemanticTokens => {
            "Semantic highlighting layered over syntax highlighting"
        }
        GlobalField::IntelSignatureHelp => "Parameter hints while typing a call",
        GlobalField::IntelFormatOnSave => "Run the language server formatter before saving",
        GlobalField::IntelRustAllFeatures => "rust-analyzer cargo.allFeatures",
        GlobalField::IntelRustFeatures => "Comma-separated Cargo features for rust-analyzer",
        GlobalField::IntelRustCheck => "clippy, check or none (rust-analyzer check on save)",
        GlobalField::IntelRustProcMacro => "rust-analyzer procMacro.enable",
        GlobalField::IntelRustAutoimport => "rust-analyzer completion.autoimport.enable",
        GlobalField::IntelRustPostfix => "rust-analyzer completion.postfix.enable",
        GlobalField::IntelCargoCompletion => {
            "Built-in dependency name/version/feature completion in Cargo.toml"
        }
        GlobalField::IntelCargoTtl => {
            "crates.io sparse-index cache lifetime in hours; offline uses the local registry cache"
        }
        GlobalField::RestoreSession => {
            "Reopen the files and cursors from the last session at startup"
        }
        GlobalField::AutosaveFocusLoss => "Save dirty files when the terminal window loses focus",
        GlobalField::MouseWheelLines => "Lines scrolled per mouse-wheel notch, e.g. 3",
        GlobalField::AiMenus => "Invent context-aware AI actions in the palette and context menus",
        GlobalField::AiMenuCap => "Most invented AI entries shown per menu, 1 to 24",
        GlobalField::StickyScroll => {
            "Pin enclosing scope lines at the top of the editor while scrolling"
        }
        GlobalField::LudicrousEnabled => {
            "Master switch for the twenty ludicrous AI commands (docs/ludicrous-ai.md)"
        }
        GlobalField::LudicrousDisabled => "Feature ids switched off, e.g. L-02, L-17",
        GlobalField::LudicrousRouting => {
            "local-first, balanced or quality-first cost/latency routing"
        }
        GlobalField::LudicrousBudgetCents => {
            "Per-task custom-model budget cap in cents, e.g. 100 = $1.00; 0 = no cap"
        }
        GlobalField::LudicrousMaxTimelines => "Parallel counterfactual timelines, 2-4",
        GlobalField::LudicrousMemoryDecayDays => {
            "Memory Palace entries decay to zero weight over this many days, e.g. 90"
        }
        GlobalField::LudicrousGhost => "Pair-Programmer Telepathy ghost completion candidates",
        GlobalField::LudicrousSovereigntyLog => {
            "Log every ludicrous invocation to .termed/ludicrous/sovereignty.log"
        }
        GlobalField::LudicrousHealAttempts => "Self-Healing Build loop bound, 1-5 attempts",
    }
}

fn tri_state(value: Option<bool>) -> String {
    match value {
        None => String::new(),
        Some(true) => "on".into(),
        Some(false) => "off".into(),
    }
}

fn parse_tri_state(input: &str) -> Option<bool> {
    match input.trim() {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

fn set_global_field(prefs: &mut Preferences, field: GlobalField, input: &str) -> Result<()> {
    match field {
        GlobalField::WordWrap => prefs.editor.word_wrap = parse_tri_state(input),
        GlobalField::Toolbar => prefs.editor.toolbar = parse_tri_state(input),
        GlobalField::Truecolor => prefs.editor.truecolor = parse_tri_state(input),
        GlobalField::DpiScale => {
            prefs.editor.dpi_scale = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a DPI scale from 1.0 to 4.0"))?
        }
        GlobalField::ImageProtocol => {
            prefs.editor.image_protocol = input.trim().to_ascii_lowercase()
        }
        GlobalField::CellPixels => prefs.editor.cell_pixels = input.trim().into(),
        GlobalField::SearchMaxResults => {
            prefs.search.max_results = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a search result limit from 1 to 100000"))?
        }
        GlobalField::DisabledSkills => prefs.disabled_skills = csv(input),
        GlobalField::AutofixMaxFileBytes => {
            prefs.autofix.max_file_bytes = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a max file size in bytes"))?
        }
        GlobalField::AutofixMaxProposals => {
            prefs.autofix.max_proposals = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a max proposal count"))?
        }
        GlobalField::AguiPort => {
            prefs.agui_port = if input.trim().is_empty() {
                None
            } else {
                Some(
                    input
                        .trim()
                        .parse()
                        .map_err(|_| anyhow::anyhow!("Enter a port number, or empty for off"))?,
                )
            }
        }
        GlobalField::IntelServers => {
            let mut servers = std::collections::BTreeMap::new();
            for part in input.split(';') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                let (lang, cmd) = part.split_once('=').ok_or_else(|| {
                    anyhow::anyhow!("Use language=command pairs separated by ';'")
                })?;
                servers.insert(lang.trim().to_ascii_lowercase(), cmd.trim().to_string());
            }
            prefs.intellisense.servers = servers;
        }
        GlobalField::IntelTriggerChars => {
            prefs.intellisense.completion_trigger_chars = input.into()
        }
        GlobalField::IntelMaxItems => {
            prefs.intellisense.completion_max_items = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a number"))?
        }
        GlobalField::IntelRustFeatures => prefs.intellisense.rust_features = csv(input),
        GlobalField::IntelRustCheck => {
            prefs.intellisense.rust_check = input.trim().to_ascii_lowercase()
        }
        GlobalField::MouseWheelLines => {
            prefs.editor.mouse_wheel_lines = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter wheel lines from 1 to 20"))?
        }
        GlobalField::AiMenuCap => {
            prefs.editor.ai_menu_cap = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter an entry cap from 1 to 24"))?
        }
        GlobalField::IntelCargoTtl => {
            prefs.intellisense.cargo_index_ttl_hours = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a number"))?
        }
        GlobalField::LudicrousDisabled => prefs.ludicrous.disabled = csv(input),
        GlobalField::LudicrousRouting => {
            prefs.ludicrous.routing = input.trim().to_ascii_lowercase()
        }
        GlobalField::LudicrousBudgetCents => {
            prefs.ludicrous.budget_cents = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter budget cents, e.g. 100"))?
        }
        GlobalField::LudicrousMaxTimelines => {
            prefs.ludicrous.max_timelines =
                input.parse().map_err(|_| anyhow::anyhow!("Enter 2-4"))?
        }
        GlobalField::LudicrousMemoryDecayDays => {
            prefs.ludicrous.memory_decay_days = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter days, e.g. 90"))?
        }
        GlobalField::LudicrousHealAttempts => {
            prefs.ludicrous.heal_attempts =
                input.parse().map_err(|_| anyhow::anyhow!("Enter 1-5"))?
        }
        _ => bail!("This setting is a toggle"),
    }
    Ok(())
}

fn on(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}
fn auto(b: Option<bool>) -> &'static str {
    match b {
        None => "automatic",
        Some(true) => "on",
        Some(false) => "off",
    }
}
fn cycle(b: Option<bool>) -> Option<bool> {
    match b {
        None => Some(true),
        Some(true) => Some(false),
        Some(false) => None,
    }
}
fn csv(s: &str) -> Vec<String> {
    s.split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}
/// Task-oriented settings group for an agent-config path. The panel is
/// organized by what the user is trying to do, not config-file order:
/// the ONNX runtime mode first, its advanced knobs grouped after it.
fn agent_group(path: &str) -> &'static str {
    if path == "agent.onnx.preset" {
        "ONNX Runtime"
    } else if path.starts_with("agent.onnx.memory.") {
        "ONNX Advanced · Memory"
    } else if path.starts_with("agent.onnx.") {
        "ONNX Advanced"
    } else if path.starts_with("agent.retrieval.") {
        "Retrieval"
    } else {
        "Agent"
    }
}

/// Task-oriented settings group for a global-config path.
fn global_group(path: &str) -> &'static str {
    if path.starts_with("editor.") {
        "Editor"
    } else if path.starts_with("intellisense.") {
        "IntelliSense"
    } else if path.starts_with("ludicrous.") {
        "Ludicrous AI"
    } else if path.starts_with("autofix.") {
        "Unattended fixes"
    } else if path.starts_with("search.") {
        "Search"
    } else {
        "General"
    }
}

fn value(field: Field, a: &AgentConfig) -> String {
    match field {
        Field::Backend => a.backend.clone(),
        Field::Command => a.command.clone(),
        Field::Model => a.model.clone(),
        Field::Endpoint => a.endpoint.clone(),
        Field::LocalEndpoint => a.local_endpoint.clone(),
        Field::ApiKeyEnv => a.api_key_env.clone(),
        Field::Instructions => a.instructions.clone(),
        Field::MaxSteps => a.max_steps.to_string(),
        Field::ReadOnly => on(a.read_only).into(),
        Field::Commands => match a.commands {
            CommandPolicy::Ask => "ask",
            CommandPolicy::Deny => "deny",
            CommandPolicy::RiskAssessed => "risk_assessed",
            CommandPolicy::Allow => "allow",
        }
        .into(),
        Field::Plugins => on(a.plugins).into(),
        Field::AllowedPlugins => a.allowed_plugins.join(", "),
        Field::Skills => a.skills.join(", "),
        Field::SubAgents => on(a.sub_agents).into(),
        Field::MaxDelegations => a.max_delegations.to_string(),
        Field::Timeout => a.task_timeout_secs.to_string(),
        Field::AutoContext => on(a.auto_context).into(),
        Field::Provider => a.provider.clone(),
        Field::MaxDepth => a.max_agent_depth.to_string(),
        Field::Concurrency => a.max_concurrent_tasks.to_string(),
        Field::StallTimeout => a.stall_timeout_secs.to_string(),
        Field::GeneratedTools => on(a.generated_tools).into(),
        Field::OutputTokens => a.max_output_tokens.to_string(),
        Field::OnnxPreset => a.onnx.preset.clone(),
        Field::OnnxProviders => {
            if a.onnx.execution_providers.is_empty() {
                "auto".into()
            } else {
                a.onnx.execution_providers.join(", ")
            }
        }
        Field::OnnxPrecision => a.onnx.precision.clone(),
        Field::OnnxThreads => a.onnx.intra_threads.to_string(),
        Field::OnnxContext => a.onnx.context_length.to_string(),
        Field::OnnxPrefixCache => on(a.onnx.prefix_cache).into(),
        Field::OnnxAdminHacks => on(a.onnx.memory.admin_opt_in).into(),
        Field::OnnxSharedMemoryIpc => on(a.onnx.memory.shared_memory_ipc).into(),
        Field::OnnxTemperature => a.onnx.temperature.to_string(),
        Field::OnnxTopP => a.onnx.top_p.to_string(),
        Field::OnnxTopK => a.onnx.top_k.to_string(),
        Field::OnnxMinP => a.onnx.min_p.to_string(),
        Field::OnnxDraftModel => a.onnx.draft_model.clone(),
        Field::EmbeddingPooling => a.onnx.embedding_pooling.clone(),
        Field::RetrievalHybrid => on(a.retrieval.hybrid).into(),
        Field::RetrievalAgentContext => on(a.retrieval.agent_context).into(),
        Field::AutoAllowThreshold => a.auto_allow_threshold.to_string(),
        Field::BlockThreshold => a.block_threshold.to_string(),
        Field::ShellCommand => a.shell_command.clone(),
        Field::PythonCommand => a.python_command.clone(),
        Field::JevUrl => a.jev_url.clone(),
        Field::DeniedPlugins => a.denied_plugins.join(", "),
        Field::EmbeddingModel => a.embedding_model.clone(),
        Field::OnnxDeviceId => a.onnx.device_id.map(|v| v.to_string()).unwrap_or_default(),
        Field::OnnxInterThreads => a.onnx.inter_threads.to_string(),
        Field::OnnxGraphOptimization => a.onnx.graph_optimization.clone(),
        Field::OnnxOptimizedCache => on(a.onnx.optimized_cache).into(),
        Field::OnnxEpContextCache => on(a.onnx.ep_context_cache).into(),
        Field::OnnxAllowSpinning => on(a.onnx.allow_spinning).into(),
        Field::OnnxSpinDuration => a.onnx.spin_duration_us.to_string(),
        Field::OnnxThreadAffinity => a.onnx.thread_affinity.clone(),
        Field::OnnxMemoryPattern => on(a.onnx.memory_pattern).into(),
        Field::OnnxCpuArena => on(a.onnx.cpu_arena).into(),
        Field::OnnxDenormalAsZero => on(a.onnx.denormal_as_zero).into(),
        Field::OnnxPrepacking => on(a.onnx.prepacking).into(),
        Field::OnnxDeterministic => on(a.onnx.deterministic).into(),
        Field::OnnxProfiling => a.onnx.profiling.clone(),
        Field::OnnxWarmup => on(a.onnx.warmup).into(),
        Field::OnnxChunkedPrefill => a.onnx.chunked_prefill_tokens.to_string(),
        Field::OnnxPrefixCacheEntries => a.onnx.prefix_cache_entries.to_string(),
        Field::OnnxPrefixCacheMb => a.onnx.prefix_cache_mb.to_string(),
        Field::OnnxRepetitionPenalty => a.onnx.repetition_penalty.to_string(),
        Field::OnnxFrequencyPenalty => a.onnx.frequency_penalty.to_string(),
        Field::OnnxPresencePenalty => a.onnx.presence_penalty.to_string(),
        Field::OnnxSeed => a.onnx.seed.map(|v| v.to_string()).unwrap_or_default(),
        Field::OnnxSpeculativeTokens => a.onnx.speculative_tokens.to_string(),
        Field::EmbeddingQueryPrefix => a.onnx.embedding_query_prefix.clone().unwrap_or_default(),
        Field::EmbeddingPassagePrefix => {
            a.onnx.embedding_passage_prefix.clone().unwrap_or_default()
        }
        Field::EmbeddingDimensions => a.onnx.embedding_dimensions.to_string(),
        Field::EmbeddingBatchTokens => a.onnx.embedding_batch_tokens.to_string(),
        Field::EmbeddingMaxLength => a.onnx.embedding_max_length.to_string(),
        Field::RerankModel => a.onnx.rerank_model.clone(),
        Field::OnnxLockWeights => on(a.onnx.memory.lock_weights).into(),
        Field::OnnxLargePages => on(a.onnx.memory.large_pages).into(),
        Field::OnnxMmapWeights => on(a.onnx.memory.mmap_weights).into(),
        Field::OnnxPCorePinning => on(a.onnx.memory.p_core_pinning).into(),
        Field::OnnxPriorityBoost => on(a.onnx.memory.priority_boost).into(),
        Field::OnnxTimerResolution => a.onnx.memory.timer_resolution_ms.to_string(),
        Field::OnnxNumaAware => on(a.onnx.memory.numa_aware).into(),
        Field::OnnxGpuPinnedMemory => on(a.onnx.memory.gpu_pinned_memory).into(),
        Field::OnnxPrefetch => on(a.onnx.memory.prefetch).into(),
        Field::OnnxProtectIndexAndCache => on(a.onnx.memory.protect_index_and_cache).into(),
        Field::OnnxMaxLockedMb => a.onnx.memory.max_locked_mb.to_string(),
        Field::RetrievalMmrLambda => a.retrieval.mmr_lambda.to_string(),
        Field::RetrievalPersistIndex => on(a.retrieval.persist_index).into(),
        Field::RetrievalChunkBytes => a.retrieval.chunk_bytes.to_string(),
        Field::RetrievalChunkOverlapLines => a.retrieval.chunk_overlap_lines.to_string(),
        Field::RetrievalMinScore => a.retrieval.min_score.to_string(),
        Field::RetrievalMaxHitsPerFile => a.retrieval.max_hits_per_file.to_string(),
        Field::RetrievalAgentContextBytes => a.retrieval.agent_context_bytes.to_string(),
    }
}

fn hint(field: Field) -> &'static str {
    match field {
        Field::Backend => {
            "auto, builtin, custom, or a detected ACP agent name; external agents must support MCP for plugin tools"
        }
        Field::Command => {
            "Quoted argv is supported, e.g. python3 '/path/my agent.py'; set this before choosing custom"
        }
        Field::Model => {
            "Chat/instruct model ID, e.g. onnx-community/Qwen2.5-Coder-0.5B-Instruct. Empty uses the provider default or discovers a custom server model. Embedding models (bge-, e5-, MiniLM…) belong in Embedding model, not here."
        }
        Field::Endpoint => {
            "Custom provider only: your own OpenAI-compatible server, e.g. http://127.0.0.1:11434; a bare host gets /v1, other paths are used as written."
        }
        Field::LocalEndpoint => {
            "On-device ONNX server (the default provider). Empty = http://127.0.0.1:8080/v1; loopback servers are started and managed automatically (including a managed Python environment if the selected Python lacks the ONNX packages)."
        }
        Field::ApiKeyEnv => {
            "Environment variable NAME only (e.g. OPENAI_API_KEY). Never paste a secret here"
        }
        Field::Instructions => {
            "Role and project conventions. Use Settings JSON for multi-line instructions"
        }
        Field::MaxSteps => {
            "Built-in model/tool rounds, 1–100; external ACP agents control their own budgets"
        }
        Field::ReadOnly => {
            "Built-in: block edits, shell and plugins. External ACP processes are trusted, not sandboxed"
        }
        Field::Commands => {
            "ask (default), deny, risk_assessed (auto-allow low-risk commands), or allow (never ask); destructive commands stay blocked"
        }
        Field::Plugins => {
            "Discover plugins and request execution; every AI plugin command needs approval"
        }
        Field::AllowedPlugins => {
            "Comma-separated plugin names; empty = all enabled, except explicit denials in the Plugins menu"
        }
        Field::Skills => {
            "Comma-separated enabled skill IDs to attach to every prompt; others can be read on demand"
        }
        Field::SubAgents => {
            "Allow supervised delegation; nested coordinators must enable this too; root is depth 0"
        }
        Field::MaxDelegations => {
            "1–32 total specialist tasks shared across the entire root turn, including grandchildren"
        }
        Field::Timeout => {
            "Root turn and inherited specialist deadline, 10–1800 seconds (including approval waits)"
        }
        Field::AutoContext => {
            "Attach the open file and selection to prompts and descendant task briefs"
        }
        Field::Provider => {
            "local (on-device ONNX, default, no key or network) or custom (your own API base URL); auto inherits (sub-agents); external ACP providers are set with Backend"
        }
        Field::MaxDepth => {
            "1–3; root = 0, child = 1, grandchild = 2. Restrictions and deadline propagate at every level"
        }
        Field::Concurrency => {
            "1–8 live tasks including waiting coordinators. A full tree fails new delegation immediately instead of deadlocking"
        }
        Field::StallTimeout => {
            "15–600 seconds without agent activity; waits on children/approvals/plugins are exempt, but absolute deadlines still apply"
        }
        Field::GeneratedTools => {
            "Validated, bounded JSON/text transformation functions only. No generated code, shell, filesystem/network I/O or eval"
        }
        Field::OutputTokens => {
            "256–16384 requested completion tokens (max_tokens); inherited workers cannot increase it"
        }
        Field::OnnxPreset => {
            "High-level runtime mode: balanced, max-performance, low-latency, low-memory, battery-saver, deterministic, cpu-only or gpu. Choosing one rewrites the advanced ONNX knobs below; editing any knob by hand switches the mode to custom"
        }
        Field::OnnxProviders => {
            "Comma-separated preference order (cuda, directml, coreml, rocm, openvino, qnn, xnnpack, cpu); empty/auto = best available chain with fallback"
        }
        Field::OnnxPrecision => {
            "Weight variant: auto (GPU q4f16/fp16, CPU int8), q4, q4f16, int8, q8, fp16 or fp32; only the chosen variant downloads"
        }
        Field::OnnxThreads => "Intra-op threads for ONNX sessions; 0 = physical core count",
        Field::OnnxContext => "Prompt+output token budget for local inference; 0 = model maximum",
        Field::OnnxPrefixCache => {
            "Reuse KV cache for shared prompt prefixes across turns (system prompt + history)"
        }
        Field::OnnxAdminHacks => {
            "Master opt-in for privilege-requiring memory hacks (lock pages, large pages, priority boost); needs a one-time OS grant, safe hacks run regardless"
        }
        Field::OnnxSharedMemoryIpc => {
            "Share weights/index with the local server via shared memory instead of copies; falls back when unavailable"
        }
        Field::OnnxTemperature => "Local sampling temperature, 0–2 (0 = greedy)",
        Field::OnnxTopP => "Local nucleus sampling mass, 0–1",
        Field::OnnxTopK => "Local top-k sampling cutoff; 0 = off",
        Field::OnnxMinP => "Local min-p sampling floor relative to the top token, 0–1",
        Field::OnnxDraftModel => {
            "Optional small draft model repo/directory for speculative decoding; empty = off"
        }
        Field::EmbeddingPooling => {
            "auto (per-model preset), mean, cls or last-token pooling for document embeddings"
        }
        Field::RetrievalHybrid => {
            "Fuse BM25 lexical ranking with dense vectors (reciprocal rank fusion) for code search"
        }
        Field::RetrievalAgentContext => {
            "Inject hybrid-retrieved workspace chunks into agent prompts automatically"
        }
        Field::AutoAllowThreshold => {
            "Shell commands scoring below this risk (0–1) run without asking; 0 = always ask. TERMED_AUTO_ALLOW=0 forces 0"
        }
        Field::BlockThreshold => {
            "Shell commands scoring at or above this risk (0–1) are blocked outright"
        }
        Field::ShellCommand => {
            "Shell program plus leading arguments, e.g. bash -c; empty = detect. TERMED_SHELL overrides"
        }
        Field::PythonCommand => {
            "Python interpreter for the local ONNX server; empty = python3 (python on Windows). TERMED_PYTHON overrides. If it lacks onnxruntime/tokenizers/numpy, termed prepares ~/.config/termed/python-env automatically (TERMED_NO_MANAGED_PYTHON=1 disables)"
        }
        Field::JevUrl => {
            "Jev decision endpoint; empty = default. The key stays environment-only (TERMED_JEV_API_KEY); TERMED_JEV_URL overrides"
        }
        Field::DeniedPlugins => {
            "Comma-separated plugin names the AI may never run; also toggled per plugin in the Plugins menu"
        }
        Field::EmbeddingModel => {
            "Encoder model for semantic search, e.g. Xenova/bge-small-en-v1.5: Hugging Face repo id or local directory; empty = built-in default. Chat models belong in Model, not here. TERMED_EMBEDDING_MODEL overrides"
        }
        Field::OnnxDeviceId => {
            "GPU/NPU device index for providers that take one; empty = provider default"
        }
        Field::OnnxInterThreads => {
            "Inter-op threads for parallel graph execution; 0 = runtime default, at most 256"
        }
        Field::OnnxGraphOptimization => {
            "Graph optimization level: all, extended, basic or disabled"
        }
        Field::OnnxOptimizedCache => {
            "Cache the optimized graph on disk so later loads skip optimization"
        }
        Field::OnnxEpContextCache => {
            "Cache compiled execution-provider context on disk so later loads skip kernel compilation"
        }
        Field::OnnxAllowSpinning => {
            "Let thread pools spin briefly for work (lower latency, more idle CPU)"
        }
        Field::OnnxSpinDuration => {
            "Spin window bound in microseconds when spinning is on; 0 = runtime default"
        }
        Field::OnnxThreadAffinity => {
            "Intra-op thread affinities, e.g. 1,2;3,4; empty = runtime default"
        }
        Field::OnnxMemoryPattern => {
            "Memory-pattern optimization: plan allocations from a warmup shape"
        }
        Field::OnnxCpuArena => "CPU memory arena (BFC allocator) for activation buffers",
        Field::OnnxDenormalAsZero => "Flush denormal floats to zero in CPU kernels",
        Field::OnnxPrepacking => "Prepack constant weights into kernel-friendly layouts at load",
        Field::OnnxDeterministic => "Deterministic compute: reproducible, usually slower",
        Field::OnnxProfiling => "Profiling output path prefix; empty = profiling off",
        Field::OnnxWarmup => {
            "Run a tiny warmup inference after load so lazy allocation misses the first real token"
        }
        Field::OnnxChunkedPrefill => {
            "Prefill chunk size in tokens, at most 65536; 0 = single prefill"
        }
        Field::OnnxPrefixCacheEntries => "Prefix KV cache capacity in entries, at most 1024",
        Field::OnnxPrefixCacheMb => "Prefix KV cache capacity in MiB, at most 65536",
        Field::OnnxRepetitionPenalty => "Local repetition penalty, 0.5–2",
        Field::OnnxFrequencyPenalty => "Local frequency penalty, -2 to 2",
        Field::OnnxPresencePenalty => "Local presence penalty, -2 to 2",
        Field::OnnxSeed => "Fixed sampling seed for reproducible output; empty = random",
        Field::OnnxSpeculativeTokens => "Tokens proposed per speculative-decoding step, at most 32",
        Field::EmbeddingQueryPrefix => {
            "Query instruction prefix; empty = per-model preset, a single space forces no prefix"
        }
        Field::EmbeddingPassagePrefix => {
            "Passage instruction prefix; empty = per-model preset, a single space forces no prefix"
        }
        Field::EmbeddingDimensions => {
            "Matryoshka truncation: keep this many leading dimensions, at most 8192; 0 = full width"
        }
        Field::EmbeddingBatchTokens => "Token budget per embedding batch, 128–1048576",
        Field::EmbeddingMaxLength => "Encoder truncation length in tokens, 16–8192",
        Field::RerankModel => {
            "Optional cross-encoder model for reranking retrieval candidates; empty = no reranker"
        }
        Field::OnnxLockWeights => {
            "Lock weight pages in RAM; privilege-requiring, needs admin opt-in plus the OS grant"
        }
        Field::OnnxLargePages => {
            "Back weights with large (2 MiB) pages; privilege-requiring, needs admin opt-in plus the OS grant"
        }
        Field::OnnxMmapWeights => {
            "Memory-map weight files so the OS page cache is the single shared copy"
        }
        Field::OnnxPCorePinning => {
            "Pin inference threads to performance cores on hybrid CPUs where the OS permits"
        }
        Field::OnnxPriorityBoost => {
            "Raise server scheduling priority; privilege-requiring, needs admin opt-in plus the OS grant"
        }
        Field::OnnxTimerResolution => {
            "Requested OS timer resolution in ms, at most 15; 0 = OS default, 1 = finest"
        }
        Field::OnnxNumaAware => "Place weights and thread pools on the NUMA node that runs them",
        Field::OnnxGpuPinnedMemory => {
            "Page-locked host buffers for GPU transfers; falls back to pageable buffers"
        }
        Field::OnnxPrefetch => "Prefetch/pre-fault weight and index pages at load",
        Field::OnnxProtectIndexAndCache => {
            "Mark loaded index/cache pages read-only where the OS supports it"
        }
        Field::OnnxMaxLockedMb => {
            "Cap on locked memory in MiB, at most 1048576; 0 = server-chosen bound"
        }
        Field::RetrievalMmrLambda => {
            "Maximal-marginal-relevance lambda: 1 = pure relevance, 0 = pure diversity"
        }
        Field::RetrievalPersistIndex => {
            "Persist the embeddings index in the user config directory between runs"
        }
        Field::RetrievalChunkBytes => {
            "Chunk budget in bytes before splitting at a line boundary, 128–65536"
        }
        Field::RetrievalChunkOverlapLines => {
            "Lines of overlap carried into the next chunk, at most 64"
        }
        Field::RetrievalMinScore => {
            "Minimum dense cosine score for a hit to count as related, -1 to 1"
        }
        Field::RetrievalMaxHitsPerFile => {
            "Cap hits per file so one file cannot flood results, at most 1000"
        }
        Field::RetrievalAgentContextBytes => {
            "Byte budget for retrieved context injected per turn, at most 1048576"
        }
    }
}

impl App {
    pub fn reload_skills(&mut self) {
        self.skills =
            crate::skills::discover(&self.explorer.root, &self.preferences.disabled_skills);
    }

    pub(crate) fn apply_preferences(&mut self, prefs: Preferences) -> Result<()> {
        prefs.validate()?;
        let mut check = crate::agent::Agent::new(self.explorer.root.clone());
        check
            .configure(prefs.agent.clone(), String::new())
            .map_err(anyhow::Error::msg)?;
        let restart = self.agent.options != prefs.agent;
        if (restart || self.preferences.sub_agents != prefs.sub_agents)
            && (self.agent.is_working() || self.automation.busy())
        {
            bail!("Stop the AI turn before changing agent or sub-agent settings");
        }
        if restart {
            self.agent.stop();
            self.automation.bridge = None;
        }
        self.settings.minimap = prefs.editor.minimap;
        self.settings.whitespace = prefs.editor.whitespace;
        self.settings.indent_guides = prefs.editor.indent_guides;
        self.settings.line_numbers = prefs.editor.line_numbers;
        self.settings.word_wrap = prefs.editor.word_wrap;
        self.settings.toolbar = prefs.editor.toolbar;
        self.settings.nerd_font = prefs.editor.nerd_font;
        self.settings.force_compact = prefs.editor.mobile;
        // Environment overrides keep winning over the persisted graphics
        // values, matching startup; the persisted value applies otherwise.
        self.graphics.dpi_scale = std::env::var("TERMED_DPI")
            .ok()
            .and_then(|v| crate::graphics::parse_dpi_scale(&v))
            .unwrap_or(prefs.editor.dpi_scale);
        self.graphics.protocol = if std::env::var_os("TERMED_IMAGE_PROTOCOL").is_some() {
            crate::graphics::Protocol::detect()
        } else {
            crate::graphics::Protocol::from_config(&prefs.editor.image_protocol)
                .unwrap_or_else(crate::graphics::Protocol::detect)
        };
        if let Some(cell) = std::env::var("TERMED_CELL_PIXELS")
            .ok()
            .and_then(|v| crate::graphics::parse_cell_pixels(&v))
            .or_else(|| crate::graphics::parse_cell_pixels(&prefs.editor.cell_pixels))
        {
            self.image_cell_pixels = cell;
        }
        self.autofix = crate::autofix::Policy {
            enabled: prefs.autofix.enabled,
            apply_high_confidence: prefs.autofix.apply_high_confidence,
            max_file_bytes: prefs.autofix.max_file_bytes,
            max_proposals: prefs.autofix.max_proposals,
        };
        self.search.options.max_results = prefs.search.max_results;
        self.search.options.ignore_binary = prefs.search.ignore_binary;
        self.search.limit_input = prefs.search.max_results.to_string();
        self.search.limit_error = false;
        self.update_search();
        if !prefs.editor.theme.is_empty() {
            self.set_theme(&prefs.editor.theme);
        }
        self.preferences = prefs;
        self.reload_skills();
        if restart || !self.agent.running() {
            self.agent
                .configure(
                    self.preferences.agent.clone(),
                    crate::skills::context(&self.skills, &self.preferences.agent.skills),
                )
                .map_err(anyhow::Error::msg)?;
        }
        self.management.load_error = None;
        Ok(())
    }

    pub(crate) fn ensure_preferences_writable(&self) -> Result<()> {
        let user = config::user_settings_path();
        let mut paths = vec![crate::search::absolute_path(&user)];
        // Until a user file exists, the legacy workspace file is the active
        // migration source and its unsaved edits must also be protected.
        if !user.exists() {
            paths.push(crate::search::absolute_path(&config::settings_path(
                &self.explorer.root,
            )));
        }
        if self.editors.iter().any(|e| {
            e.doc.is_dirty() && e.doc.path.as_ref().is_some_and(|path| paths.contains(path))
        }) {
            bail!("Settings JSON has unsaved edits; save it and reload settings first");
        }
        if self.management.load_error.is_some() {
            bail!("Fix the invalid settings JSON and reload it before saving menu changes");
        }
        Ok(())
    }

    /// Validate and write before mutating live preferences. No apparent
    /// success when the configuration directory is read-only.
    pub fn save_preferences(&mut self, prefs: Preferences) -> Result<()> {
        self.ensure_preferences_writable()?;
        prefs.validate()?;
        let mut check = crate::agent::Agent::new(self.explorer.root.clone());
        check
            .configure(prefs.agent.clone(), String::new())
            .map_err(anyhow::Error::msg)?;
        if (self.agent.options != prefs.agent || self.preferences.sub_agents != prefs.sub_agents)
            && (self.agent.is_working() || self.automation.busy())
        {
            bail!("Stop the AI turn before changing agent or sub-agent settings");
        }
        prefs.save(&self.explorer.root)?;
        self.apply_preferences(prefs)?;
        Ok(())
    }

    pub fn reload_preferences(&mut self) {
        match Preferences::load(&self.explorer.root).and_then(|p| self.apply_preferences(p)) {
            Ok(()) => self.toast("Settings reloaded", ToastKind::Success),
            Err(e) => {
                self.management.load_error = Some(e.to_string());
                self.toast(format!("Settings: {e:#}"), ToastKind::Error);
            }
        }
    }

    pub(crate) fn persist_editor_preferences(&mut self) {
        let mut prefs = self.preferences.clone();
        prefs.editor.theme = self.theme.name.clone();
        prefs.editor.minimap = self.settings.minimap;
        prefs.editor.whitespace = self.settings.whitespace;
        prefs.editor.indent_guides = self.settings.indent_guides;
        prefs.editor.line_numbers = self.settings.line_numbers;
        prefs.editor.word_wrap = self.settings.word_wrap;
        prefs.editor.toolbar = self.settings.toolbar;
        if let Err(e) = self.save_preferences(prefs) {
            self.toast(format!("Settings not saved: {e:#}"), ToastKind::Error);
        }
    }

    /// Re-derive the image cell size after startup/resize. A configured or
    /// environment override wins over terminal detection.
    pub fn refresh_cell_pixels(
        &mut self,
        window_width: u16,
        window_height: u16,
        columns: u16,
        rows: u16,
    ) {
        if let Some(cell) = std::env::var("TERMED_CELL_PIXELS")
            .ok()
            .and_then(|v| crate::graphics::parse_cell_pixels(&v))
            .or_else(|| crate::graphics::parse_cell_pixels(&self.preferences.editor.cell_pixels))
        {
            self.image_cell_pixels = cell;
        } else {
            self.image_cell_pixels = crate::graphics::cell_pixels(
                window_width,
                window_height,
                columns,
                rows,
                self.image_cell_pixels,
            );
        }
    }

    pub(crate) fn management_items(&mut self, mode: PaletteMode) -> (Vec<String>, Vec<String>) {
        let mut rows: Vec<(String, String)> = Vec::new();
        let mut row = |title: String, hint: String| rows.push((title, hint));
        match mode {
            PaletteMode::Settings => {
                for (label, description) in [
                    (
                        "AI agent configuration",
                        "Backend, model, API endpoint, instructions and permissions",
                    ),
                    ("Sub-agents", "Create and configure specialist profiles"),
                    ("Skills", "Manage local Markdown instruction skills"),
                    ("Plugins", "Commands, enable/disable and AI access"),
                    (
                        "Backends",
                        "Jev decisions, MCP tools, embeddings and unattended agents",
                    ),
                ] {
                    row(label.into(), description.into());
                }
                for &(field, label, path) in GLOBAL_FIELDS {
                    let v = global_value(field, &self.preferences);
                    let modified = v != global_value(field, &Preferences::default());
                    let display = if matches!(field, GlobalField::Theme) && v.is_empty() {
                        self.theme.name.clone()
                    } else if v.is_empty() {
                        "(default / empty)".into()
                    } else {
                        v
                    };
                    row(
                        format!(
                            "{} · {label}: {display}{}",
                            global_group(path),
                            if modified { " ●" } else { "" }
                        ),
                        global_field_hint(field),
                    );
                }
                row(
                    "Open User Settings JSON".into(),
                    config::user_settings_path().display().to_string(),
                );
                row(
                    "Reload Settings from Disk".into(),
                    "Applies validated user settings (or a legacy workspace file)".into(),
                );
            }
            PaletteMode::AgentSettings | PaletteMode::SubAgentSettings => {
                let sub = mode == PaletteMode::SubAgentSettings;
                let profile = self
                    .management
                    .sub_agent
                    .as_ref()
                    .and_then(|id| self.preferences.sub_agents.iter().find(|p| &p.id == id));
                let config = if sub {
                    profile.map(|p| &p.agent).unwrap_or(&self.preferences.agent)
                } else {
                    &self.preferences.agent
                };
                row(
                    if sub {
                        "← Sub-agents"
                    } else {
                        "← Settings"
                    }
                    .into(),
                    "Back to the previous menu".into(),
                );
                if sub {
                    row(
                        format!("Enabled: {}", on(profile.is_some_and(|p| p.enabled))),
                        "Enter to toggle".into(),
                    );
                    row(
                        format!("Name: {}", profile.map(|p| p.name.as_str()).unwrap_or("")),
                        "Display name".into(),
                    );
                    row(
                        format!(
                            "Description: {}",
                            profile.map(|p| p.description.as_str()).unwrap_or("")
                        ),
                        "Helps the main AI choose a specialist".into(),
                    );
                }
                for &(field, label, path) in FIELDS.iter().skip(if sub { 2 } else { 0 }) {
                    let v = value(field, config);
                    let modified = v != value(field, &AgentConfig::default());
                    let display = if !sub && v.is_empty() && config.uses_local() {
                        match field {
                            Field::LocalEndpoint => {
                                format!("{} (default)", crate::provider::LOCAL_ENDPOINT)
                            }
                            Field::Model => format!(
                                "{} (first model the local server loads)",
                                crate::provider::LOCAL_MODEL
                            ),
                            _ => "(default / empty)".into(),
                        }
                    } else if v.is_empty() {
                        "(default / empty)".into()
                    } else {
                        v
                    };
                    row(
                        format!(
                            "{} · {label}: {display}{}",
                            agent_group(path),
                            if modified { " ●" } else { "" }
                        ),
                        field_hint(field),
                    );
                }
                if sub {
                    row("Delete Sub-agent…".into(), "Requires confirmation".into());
                } else {
                    row(
                        if config.uses_local() {
                            "Local ONNX inference: on this machine (default)".into()
                        } else {
                            "Use Local ONNX Inference".into()
                        },
                        format!(
                            "Built-in · on-device model via ONNX Runtime · {} · no key, no network",
                            crate::provider::local_endpoint(config)
                        ),
                    );
                    row("Show Agent Overwatch".into(),"Task tree, progress, deadlines, terminal results and blockers in the agent panel".into());
                    row(
                        "Reset ONNX runtime mode to Balanced".into(),
                        "Rewrites the advanced ONNX knobs to the balanced preset; admin memory-hack opt-in is preserved".into(),
                    );
                    row(
                        "Reset retrieval settings to defaults".into(),
                        "Hybrid search, chunking and context budgets back to shipped defaults"
                            .into(),
                    );
                    row(
                        "Reset agent configuration to defaults".into(),
                        "Backend, provider, model, ONNX mode and retrieval back to shipped defaults".into(),
                    );
                    row(
                        "Remove Saved API Key".into(),
                        if crate::credentials::saved_key_exists() {
                            "A saved key file from an earlier version is on disk; local inference never reads it".into()
                        } else {
                            "No saved key file on disk".into()
                        },
                    );
                }
            }
            PaletteMode::SubAgents => {
                row("← Settings".into(), "Back to the main Settings menu".into());
                row(
                    "New Sub-agent…".into(),
                    "Add an isolated built-in specialist".into(),
                );
                for p in &self.preferences.sub_agents {
                    row(
                        format!("[{}] {} ({})", on(p.enabled), p.name, p.id),
                        p.description.clone(),
                    );
                }
            }
            PaletteMode::Skills => {
                self.reload_skills();
                row("← Settings".into(), "Back to the main Settings menu".into());
                row(
                    "New Skill…".into(),
                    "Create .termed/skills/<id>/SKILL.md and edit it".into(),
                );
                row(
                    "Reload Skills".into(),
                    "Discover workspace and user skills".into(),
                );
                for skill in &self.skills {
                    row(
                        format!("[{}] {} ({})", on(skill.enabled), skill.name, skill.id),
                        skill.description.clone(),
                    );
                }
            }
            PaletteMode::SkillActions => {
                row("← Skills".into(), "Back to the Skills menu".into());
                if let Some(skill) = self
                    .management
                    .skill
                    .as_ref()
                    .and_then(|id| self.skills.iter().find(|s| &s.id == id))
                {
                    row(
                        format!("{} skill", if skill.enabled { "Disable" } else { "Enable" }),
                        "Disabled skills are never exposed to the AI".into(),
                    );
                    row(
                        "Edit Skill Instructions".into(),
                        skill.path.display().to_string(),
                    );
                    row(
                        format!(
                            "{} to primary agent",
                            if self.preferences.agent.skills.contains(&skill.id) {
                                "Detach"
                            } else {
                                "Attach"
                            }
                        ),
                        "Include this skill on every new prompt".into(),
                    );
                    row(
                        "Delete Skill…".into(),
                        if skill.workspace {
                            "Requires confirmation; removes SKILL.md only"
                        } else {
                            "Global skills can be disabled, not deleted here"
                        }
                        .into(),
                    );
                }
            }
            PaletteMode::PluginActions => {
                row("← Plugins".into(), "Back to the Plugins menu".into());
                if let Some(p) = self
                    .management
                    .plugin
                    .and_then(|pi| self.plugins.plugins.get(pi))
                {
                    row(
                        format!("{} plugin", if p.enabled { "Disable" } else { "Enable" }),
                        p.status(),
                    );
                    row("Run Plugin Command…".into(), p.description.clone());
                    row(
                        format!(
                            "AI access: {}",
                            on(!self.preferences.agent.denied_plugins.contains(&p.name))
                        ),
                        "AI execution always needs approval; applies to workers too".into(),
                    );
                    row("Open Plugin Manifest".into(), p.dir.display().to_string());
                }
            }
            PaletteMode::PluginCommands => {
                row("← Plugin".into(), "Back to this plugin's actions".into());
                if let Some(p) = self
                    .management
                    .plugin
                    .and_then(|pi| self.plugins.plugins.get(pi))
                {
                    for c in &p.commands {
                        row(c.title.clone(), c.keys.clone().unwrap_or_default());
                    }
                }
            }
            PaletteMode::ConfirmRemoveSkill | PaletteMode::ConfirmRemoveSubAgent => {
                row("Cancel".into(), "Keep it".into());
                row("Delete".into(), "This cannot be undone".into());
            }
            PaletteMode::Backends => {
                for backend in self.backend_rows() {
                    row(backend.label, backend.description);
                }
            }
            PaletteMode::Input
            | PaletteMode::ContextMenu
            | PaletteMode::Locations
            | PaletteMode::Inspect
            | PaletteMode::Review => {}
            _ => {}
        }
        rows.into_iter().unzip()
    }

    /// One row per backend service: label, current state, and what the user can
    /// do about it. Status is read live so the panel never shows a stale claim.
    pub fn backend_rows(&self) -> Vec<BackendRow> {
        let mut rows = vec![BackendRow {
            id: BackendRowId::Back,
            label: "← Settings".into(),
            description: "Back to the main Settings menu".into(),
        }];

        // Jev typed decisions: which backend is actually answering. The
        // endpoint shown is the effective one: env override, then the
        // persisted setting, then the built-in default.
        let jev_key = std::env::var("TERMED_JEV_API_KEY")
            .ok()
            .filter(|k| !k.trim().is_empty())
            .is_some();
        let jev_url = std::env::var("TERMED_JEV_URL")
            .ok()
            .filter(|u| !u.trim().is_empty())
            .or_else(|| {
                (!self.preferences.agent.jev_url.trim().is_empty())
                    .then(|| self.preferences.agent.jev_url.clone())
            })
            .unwrap_or_else(|| "default endpoint".into());
        rows.push(BackendRow {
            id: BackendRowId::Jev,
            label: format!(
                "Jev decisions: {}",
                if jev_key {
                    format!("TypeSafe cloud ({jev_url})")
                } else {
                    format!("local heuristic (offline), endpoint {jev_url}")
                }
            ),
            description: "Typed decision service for command risk and approvals. Enter to edit the endpoint URL; the API key is environment-only (TERMED_JEV_API_KEY) and TERMED_JEV_URL overrides the saved endpoint".into(),
        });

        // MCP: how many tools are exposed and whether the bridge is running.
        let tools = crate::mcp::standard_mcp_tools().len();
        rows.push(BackendRow {
            id: BackendRowId::Mcp,
            label: format!(
                "MCP tools: {tools} exposed · bridge {}",
                if self.automation.bridge.is_some() {
                    "connected"
                } else {
                    "idle"
                }
            ),
            description: "Model Context Protocol tools exposed to external agents. Enter to reload plugins and refresh the tool bridge".into(),
        });

        // Embeddings: semantic search needs an encoder model.
        let model = if self.preferences.agent.embedding_model.trim().is_empty() {
            format!("{} (default)", crate::embeddings::DEFAULT_EMBEDDING_MODEL)
        } else {
            self.preferences.agent.embedding_model.clone()
        };
        rows.push(BackendRow {
            id: BackendRowId::Embeddings,
            label: format!("Embeddings: {model}"),
            description: "Encoder model for semantic search and agent context retrieval. Enter to change it: a Hugging Face repo id or a directory containing model.onnx; empty restores the default".into(),
        });

        // Unattended agent: off unless the user turns it on.
        rows.push(BackendRow {
            id: BackendRowId::Unattended,
            label: format!("Unattended fixes: {}", self.autofix.describe()),
            description: "Background analysis that proposes fixes for obvious problems. Enter to toggle; proposals always need approval unless high-confidence apply is enabled in Settings".into(),
        });

        rows
    }

    /// Flip the unattended-analysis switch. Approval stays required: the
    /// toggle only decides whether analysis runs, never whether edits land.
    fn toggle_automation(&mut self) -> Result<()> {
        let mut prefs = self.preferences.clone();
        prefs.autofix.enabled = !prefs.autofix.enabled;
        self.save_preferences(prefs)?;
        let note = self.autofix.describe();
        self.toast(format!("Unattended fixes: {note}"), ToastKind::Info);
        self.open_palette(PaletteMode::Backends);
        Ok(())
    }

    fn reload_plugins_and_report(&mut self) {
        self.plugins.reload();
        let count = self.plugins.plugins.len();
        self.toast(
            format!("Reloaded {count} plugin(s) and refreshed MCP tools"),
            ToastKind::Success,
        );
    }

    fn select_global_field(&mut self, field: GlobalField, label: &str) -> Result<()> {
        if matches!(field, GlobalField::Theme) {
            self.open_palette(PaletteMode::Themes);
            return Ok(());
        }
        if let Some(options) = global_options(field) {
            let current = match field {
                GlobalField::WordWrap => tri_state(self.preferences.editor.word_wrap),
                GlobalField::Toolbar => tri_state(self.preferences.editor.toolbar),
                GlobalField::Truecolor => tri_state(self.preferences.editor.truecolor),
                _ => global_value(field, &self.preferences),
            };
            self.open_picker(PickerState {
                title: label.into(),
                checked: vec![false; options.len()],
                options,
                multi: false,
                current,
                target: EditTarget::Global(field),
                return_mode: PaletteMode::Settings,
            });
            return Ok(());
        }
        let toggle = matches!(
            field,
            GlobalField::Minimap
                | GlobalField::Whitespace
                | GlobalField::IndentGuides
                | GlobalField::LineNumbers
                | GlobalField::NerdFont
                | GlobalField::Mobile
                | GlobalField::SearchIgnoreBinary
                | GlobalField::AutofixEnabled
                | GlobalField::AutofixApplyHighConfidence
                | GlobalField::IntelEnabled
                | GlobalField::IntelCompletionAuto
                | GlobalField::IntelSnippets
                | GlobalField::IntelHover
                | GlobalField::IntelDiagnostics
                | GlobalField::IntelDiagUnderline
                | GlobalField::IntelDiagGutter
                | GlobalField::IntelInlayHints
                | GlobalField::IntelSemanticTokens
                | GlobalField::IntelSignatureHelp
                | GlobalField::IntelFormatOnSave
                | GlobalField::IntelRustAllFeatures
                | GlobalField::IntelRustProcMacro
                | GlobalField::IntelRustAutoimport
                | GlobalField::IntelRustPostfix
                | GlobalField::IntelCargoCompletion
                | GlobalField::RestoreSession
                | GlobalField::AutosaveFocusLoss
                | GlobalField::AiMenus
                | GlobalField::StickyScroll
                | GlobalField::LudicrousEnabled
                | GlobalField::LudicrousGhost
                | GlobalField::LudicrousSovereigntyLog
        );
        if toggle {
            let mut prefs = self.preferences.clone();
            match field {
                GlobalField::Minimap => prefs.editor.minimap = !prefs.editor.minimap,
                GlobalField::Whitespace => prefs.editor.whitespace = !prefs.editor.whitespace,
                GlobalField::IndentGuides => {
                    prefs.editor.indent_guides = !prefs.editor.indent_guides
                }
                GlobalField::LineNumbers => prefs.editor.line_numbers = !prefs.editor.line_numbers,
                GlobalField::WordWrap => prefs.editor.word_wrap = cycle(prefs.editor.word_wrap),
                GlobalField::Toolbar => prefs.editor.toolbar = cycle(prefs.editor.toolbar),
                GlobalField::NerdFont => prefs.editor.nerd_font = !prefs.editor.nerd_font,
                GlobalField::Mobile => prefs.editor.mobile = !prefs.editor.mobile,
                GlobalField::Truecolor => prefs.editor.truecolor = cycle(prefs.editor.truecolor),
                GlobalField::SearchIgnoreBinary => {
                    prefs.search.ignore_binary = !prefs.search.ignore_binary
                }
                GlobalField::AutofixEnabled => prefs.autofix.enabled = !prefs.autofix.enabled,
                GlobalField::AutofixApplyHighConfidence => {
                    prefs.autofix.apply_high_confidence = !prefs.autofix.apply_high_confidence
                }
                GlobalField::IntelEnabled => {
                    prefs.intellisense.enabled = !prefs.intellisense.enabled
                }
                GlobalField::IntelCompletionAuto => {
                    prefs.intellisense.completion_auto_trigger =
                        !prefs.intellisense.completion_auto_trigger
                }
                GlobalField::IntelSnippets => {
                    prefs.intellisense.completion_snippets = !prefs.intellisense.completion_snippets
                }
                GlobalField::IntelHover => prefs.intellisense.hover = !prefs.intellisense.hover,
                GlobalField::IntelDiagnostics => {
                    prefs.intellisense.diagnostics = !prefs.intellisense.diagnostics
                }
                GlobalField::IntelDiagUnderline => {
                    prefs.intellisense.diagnostics_underline =
                        !prefs.intellisense.diagnostics_underline
                }
                GlobalField::IntelDiagGutter => {
                    prefs.intellisense.diagnostics_gutter = !prefs.intellisense.diagnostics_gutter
                }
                GlobalField::IntelInlayHints => {
                    prefs.intellisense.inlay_hints = !prefs.intellisense.inlay_hints
                }
                GlobalField::IntelSemanticTokens => {
                    prefs.intellisense.semantic_tokens = !prefs.intellisense.semantic_tokens
                }
                GlobalField::IntelSignatureHelp => {
                    prefs.intellisense.signature_help = !prefs.intellisense.signature_help
                }
                GlobalField::IntelFormatOnSave => {
                    prefs.intellisense.format_on_save = !prefs.intellisense.format_on_save
                }
                GlobalField::IntelRustAllFeatures => {
                    prefs.intellisense.rust_all_features = !prefs.intellisense.rust_all_features
                }
                GlobalField::IntelRustProcMacro => {
                    prefs.intellisense.rust_proc_macro = !prefs.intellisense.rust_proc_macro
                }
                GlobalField::IntelRustAutoimport => {
                    prefs.intellisense.rust_autoimport = !prefs.intellisense.rust_autoimport
                }
                GlobalField::IntelRustPostfix => {
                    prefs.intellisense.rust_postfix = !prefs.intellisense.rust_postfix
                }
                GlobalField::IntelCargoCompletion => {
                    prefs.intellisense.cargo_completion = !prefs.intellisense.cargo_completion
                }
                GlobalField::RestoreSession => {
                    prefs.editor.restore_session = !prefs.editor.restore_session
                }
                GlobalField::AutosaveFocusLoss => {
                    prefs.editor.autosave_on_focus_loss = !prefs.editor.autosave_on_focus_loss
                }
                GlobalField::AiMenus => prefs.editor.ai_menus = !prefs.editor.ai_menus,
                GlobalField::StickyScroll => {
                    prefs.editor.sticky_scroll = !prefs.editor.sticky_scroll
                }
                GlobalField::LudicrousEnabled => prefs.ludicrous.enabled = !prefs.ludicrous.enabled,
                GlobalField::LudicrousGhost => {
                    prefs.ludicrous.ghost_completions = !prefs.ludicrous.ghost_completions
                }
                GlobalField::LudicrousSovereigntyLog => {
                    prefs.ludicrous.sovereignty_log = !prefs.ludicrous.sovereignty_log
                }
                _ => unreachable!("toggle set checked above"),
            }
            self.save_preferences(prefs)?;
            self.open_palette(PaletteMode::Settings);
        } else {
            let value = global_value(field, &self.preferences);
            self.edit_value(
                EditTarget::Global(field),
                label,
                &global_field_hint(field),
                value,
            );
        }
        Ok(())
    }

    fn edit_value(&mut self, target: EditTarget, title: &str, hint: &str, value: String) {
        self.management.edit = Some(Edit {
            title: title.into(),
            hint: hint.into(),
            value,
            secret: false,
            target,
        });
        self.open_palette(PaletteMode::Input);
    }

    pub(crate) fn select_field(&mut self, field: Field, label: &str, sub: bool) -> Result<()> {
        let id = self.management.sub_agent.clone().unwrap_or_default();
        if let Some(options) = field_options(field, &self.agent.available) {
            let config = if sub {
                self.preferences
                    .sub_agents
                    .iter()
                    .find(|p| p.id == id)
                    .map(|p| &p.agent)
                    .unwrap_or(&self.preferences.agent)
            } else {
                &self.preferences.agent
            };
            let current = value(field, config);
            let multi = matches!(field_kind(field), FieldKind::MultiEnum);
            let checked = options
                .iter()
                .map(|o| current.split(',').map(str::trim).any(|v| v == o.value))
                .collect();
            self.open_picker(PickerState {
                title: label.into(),
                options,
                multi,
                checked,
                current,
                target: if sub {
                    EditTarget::Sub(id, field)
                } else {
                    EditTarget::Main(field)
                },
                return_mode: if sub {
                    PaletteMode::SubAgentSettings
                } else {
                    PaletteMode::AgentSettings
                },
            });
            return Ok(());
        }
        // Toggle fields mutate and save immediately; the rest only open a
        // text editor, so they read the live config and never pay for a
        // full Preferences clone.
        let toggle = matches!(
            field,
            Field::ReadOnly
                | Field::Plugins
                | Field::SubAgents
                | Field::GeneratedTools
                | Field::AutoContext
                | Field::OnnxPrefixCache
                | Field::OnnxAdminHacks
                | Field::OnnxSharedMemoryIpc
                | Field::RetrievalHybrid
                | Field::RetrievalAgentContext
                | Field::OnnxOptimizedCache
                | Field::OnnxEpContextCache
                | Field::OnnxAllowSpinning
                | Field::OnnxMemoryPattern
                | Field::OnnxCpuArena
                | Field::OnnxDenormalAsZero
                | Field::OnnxPrepacking
                | Field::OnnxDeterministic
                | Field::OnnxWarmup
                | Field::OnnxLockWeights
                | Field::OnnxLargePages
                | Field::OnnxMmapWeights
                | Field::OnnxPCorePinning
                | Field::OnnxPriorityBoost
                | Field::OnnxNumaAware
                | Field::OnnxGpuPinnedMemory
                | Field::OnnxPrefetch
                | Field::OnnxProtectIndexAndCache
                | Field::RetrievalPersistIndex
        );
        if toggle {
            let mut prefs = self.preferences.clone();
            let config = if sub {
                &mut prefs
                    .sub_agents
                    .iter_mut()
                    .find(|p| p.id == id)
                    .ok_or_else(|| anyhow::anyhow!("Profile no longer exists"))?
                    .agent
            } else {
                &mut prefs.agent
            };
            let onnx_before = config.onnx.clone();
            match field {
                Field::ReadOnly => config.read_only = !config.read_only,
                Field::Plugins => config.plugins = !config.plugins,
                Field::SubAgents => config.sub_agents = !config.sub_agents,
                Field::GeneratedTools => config.generated_tools = !config.generated_tools,
                Field::AutoContext => config.auto_context = !config.auto_context,
                Field::OnnxPrefixCache => config.onnx.prefix_cache = !config.onnx.prefix_cache,
                Field::OnnxAdminHacks => {
                    config.onnx.memory.admin_opt_in = !config.onnx.memory.admin_opt_in
                }
                Field::OnnxSharedMemoryIpc => {
                    config.onnx.memory.shared_memory_ipc = !config.onnx.memory.shared_memory_ipc
                }
                Field::RetrievalHybrid => config.retrieval.hybrid = !config.retrieval.hybrid,
                Field::RetrievalAgentContext => {
                    config.retrieval.agent_context = !config.retrieval.agent_context
                }
                Field::OnnxOptimizedCache => {
                    config.onnx.optimized_cache = !config.onnx.optimized_cache
                }
                Field::OnnxEpContextCache => {
                    config.onnx.ep_context_cache = !config.onnx.ep_context_cache
                }
                Field::OnnxAllowSpinning => {
                    config.onnx.allow_spinning = !config.onnx.allow_spinning
                }
                Field::OnnxMemoryPattern => {
                    config.onnx.memory_pattern = !config.onnx.memory_pattern
                }
                Field::OnnxCpuArena => config.onnx.cpu_arena = !config.onnx.cpu_arena,
                Field::OnnxDenormalAsZero => {
                    config.onnx.denormal_as_zero = !config.onnx.denormal_as_zero
                }
                Field::OnnxPrepacking => config.onnx.prepacking = !config.onnx.prepacking,
                Field::OnnxDeterministic => config.onnx.deterministic = !config.onnx.deterministic,
                Field::OnnxWarmup => config.onnx.warmup = !config.onnx.warmup,
                Field::OnnxLockWeights => {
                    config.onnx.memory.lock_weights = !config.onnx.memory.lock_weights
                }
                Field::OnnxLargePages => {
                    config.onnx.memory.large_pages = !config.onnx.memory.large_pages
                }
                Field::OnnxMmapWeights => {
                    config.onnx.memory.mmap_weights = !config.onnx.memory.mmap_weights
                }
                Field::OnnxPCorePinning => {
                    config.onnx.memory.p_core_pinning = !config.onnx.memory.p_core_pinning
                }
                Field::OnnxPriorityBoost => {
                    config.onnx.memory.priority_boost = !config.onnx.memory.priority_boost
                }
                Field::OnnxNumaAware => {
                    config.onnx.memory.numa_aware = !config.onnx.memory.numa_aware
                }
                Field::OnnxGpuPinnedMemory => {
                    config.onnx.memory.gpu_pinned_memory = !config.onnx.memory.gpu_pinned_memory
                }
                Field::OnnxPrefetch => config.onnx.memory.prefetch = !config.onnx.memory.prefetch,
                Field::OnnxProtectIndexAndCache => {
                    config.onnx.memory.protect_index_and_cache =
                        !config.onnx.memory.protect_index_and_cache
                }
                Field::RetrievalPersistIndex => {
                    config.retrieval.persist_index = !config.retrieval.persist_index
                }
                Field::Commands => {
                    config.commands = match config.commands {
                        CommandPolicy::Ask => CommandPolicy::Deny,
                        CommandPolicy::Deny => CommandPolicy::RiskAssessed,
                        CommandPolicy::RiskAssessed => CommandPolicy::Allow,
                        CommandPolicy::Allow => CommandPolicy::Ask,
                    };
                }
                _ => unreachable!("toggle set checked above"),
            }
            if config.onnx != onnx_before {
                config.onnx.preset = "custom".into();
            }
            self.save_preferences(prefs)?;
            self.open_palette(if sub {
                PaletteMode::SubAgentSettings
            } else {
                PaletteMode::AgentSettings
            });
        } else {
            let config = if sub {
                &self
                    .preferences
                    .sub_agents
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or_else(|| anyhow::anyhow!("Profile no longer exists"))?
                    .agent
            } else {
                &self.preferences.agent
            };
            let value = value(field, config);
            self.edit_value(
                if sub {
                    EditTarget::Sub(id, field)
                } else {
                    EditTarget::Main(field)
                },
                label,
                &field_hint(field),
                value,
            );
        }
        Ok(())
    }

    pub(crate) fn cancel_setting_edit(&mut self) {
        let mode = match self.management.edit.as_ref().map(|e| e.target.clone()) {
            Some(EditTarget::CreateSkill) => Some(PaletteMode::Skills),
            Some(EditTarget::CreateSub) => Some(PaletteMode::SubAgents),
            Some(EditTarget::Main(_)) => Some(PaletteMode::AgentSettings),
            Some(EditTarget::RenameSymbol { .. }) => None,
            Some(
                EditTarget::ExplorerNewFile { .. }
                | EditTarget::ExplorerNewFolder { .. }
                | EditTarget::ExplorerRename { .. }
                | EditTarget::ScmCommit
                | EditTarget::ScmCreateBranch
                | EditTarget::MacroSaveLast
                | EditTarget::BreakpointCondition { .. }
                | EditTarget::DebugEvaluate
                | EditTarget::WorkspaceRename { .. }
                | EditTarget::DataTableQuery
                | EditTarget::DataTablePivot
                | EditTarget::MacroRepeat
                | EditTarget::ProfileSave
                | EditTarget::FoldToLevel
                | EditTarget::KeybindingRecord { .. }
                | EditTarget::CollabComment
                | EditTarget::HttpAssertion
                | EditTarget::DebugWatchAdd
                | EditTarget::DebugConsoleInput
                | EditTarget::RemoteConnect,
            ) => None,
            Some(EditTarget::Ludicrous(_)) => None,
            Some(EditTarget::EmbeddingModel) => Some(PaletteMode::Backends),
            Some(EditTarget::Global(_)) => Some(PaletteMode::Settings),
            Some(_) => Some(PaletteMode::SubAgentSettings),
            None => return,
        };
        self.management.edit = None;
        if let Some(mode) = mode {
            self.open_palette(mode);
        }
    }

    pub(crate) fn management_accept(
        &mut self,
        mode: PaletteMode,
        index: Option<usize>,
        input: String,
    ) {
        if mode == PaletteMode::Input
            && let Some(edit) = &mut self.management.edit
        {
            edit.value = input.clone();
        }
        let result = self.management_action(mode, index, input);
        if let Err(e) = result {
            self.toast(crate::app::human_error(&e), ToastKind::Error);
            self.open_palette(mode);
        }
        if let (Some(index), Some(p)) = (index, self.palette.as_mut())
            && p.mode == mode
            && mode != PaletteMode::Input
            && let Some(selected) = p.filtered.iter().position(|item| item.index == index)
        {
            p.selected = selected;
        }
    }

    fn management_action(
        &mut self,
        mode: PaletteMode,
        index: Option<usize>,
        input: String,
    ) -> Result<()> {
        let i = index.unwrap_or(0);
        match mode {
            PaletteMode::Settings => match i {
                0 => self.open_palette(PaletteMode::AgentSettings),
                1 => self.open_palette(PaletteMode::SubAgents),
                2 => self.open_palette(PaletteMode::Skills),
                3 => self.open_palette(PaletteMode::Plugins),
                4 => self.open_palette(PaletteMode::Backends),
                _ if i < 5 + GLOBAL_FIELDS.len() => {
                    let (field, label, _) = GLOBAL_FIELDS[i - 5];
                    self.select_global_field(field, label)?;
                }
                _ if i == 5 + GLOBAL_FIELDS.len() => {
                    let path = config::user_settings_path();
                    if !path.exists() {
                        self.save_preferences(self.preferences.clone())?;
                    }
                    self.open_file(&path);
                }
                _ if i == 6 + GLOBAL_FIELDS.len() => {
                    self.reload_preferences();
                    self.open_palette(mode);
                }
                _ => {}
            },
            PaletteMode::AgentSettings | PaletteMode::SubAgentSettings => {
                let sub = mode == PaletteMode::SubAgentSettings;
                if i == 0 { self.open_palette(if sub { PaletteMode::SubAgents } else { PaletteMode::Settings }); }
                else if sub && i <= 3 {
                    let id = self.management.sub_agent.clone().unwrap_or_default();
                    let mut prefs = self.preferences.clone();
                    let profile = prefs.sub_agents.iter_mut().find(|p| p.id == id).ok_or_else(|| anyhow::anyhow!("Profile not found"))?;
                    match i {
                        1 => { profile.enabled = !profile.enabled; self.save_preferences(prefs)?; self.open_palette(mode); }
                        2 => self.edit_value(EditTarget::SubName(id),"Sub-agent name","Display name",profile.name.clone()),
                        _ => self.edit_value(EditTarget::SubDescription(id),"Sub-agent description","When should the main agent delegate to this specialist?",profile.description.clone()),
                    }
                } else {
                    let field_index = if sub { i - 2 } else { i - 1 };
                    if let Some(&(field,label,_)) = FIELDS.get(field_index) { self.select_field(field,label,sub)?; }
                    else if sub { self.open_palette(PaletteMode::ConfirmRemoveSubAgent); }
                    else { match field_index - FIELDS.len() {
                        0 => {
                            let mut prefs=self.preferences.clone();
                            prefs.agent.use_local();
                            self.save_preferences(prefs)?;
                            self.toast("Local ONNX inference selected; the server starts automatically when chat or embeddings are first used",ToastKind::Success);
                            self.open_palette(mode);
                        }
                        1 => {
                            let summary=serde_json::to_string_pretty(&self.automation.overwatch.snapshot(None))?;
                            self.agent.entries.push(crate::agent::Entry::Notice{text:format!("Agent overwatch\n{summary}"),error:false});
                            self.palette=None;self.show_agent=true;self.focus=crate::app::Focus::Agent;
                        }
                        2 => {
                            let mut prefs=self.preferences.clone();
                            prefs.agent.onnx.apply_preset("balanced")?;
                            self.save_preferences(prefs)?;
                            self.toast("ONNX runtime mode: balanced",ToastKind::Success);
                            self.open_palette(mode);
                        }
                        3 => {
                            let mut prefs=self.preferences.clone();
                            prefs.agent.retrieval = crate::config::RetrievalConfig::default();
                            self.save_preferences(prefs)?;
                            self.toast("Retrieval settings reset to defaults",ToastKind::Success);
                            self.open_palette(mode);
                        }
                        4 => {
                            let mut prefs=self.preferences.clone();
                            prefs.agent = AgentConfig::default();
                            self.save_preferences(prefs)?;
                            self.toast("Agent configuration reset to defaults",ToastKind::Success);
                            self.open_palette(mode);
                        }
                        5 => {
                            if self.agent.is_working()||self.automation.busy(){bail!("Stop the AI turn before removing credentials");}
                            crate::credentials::remove_saved()?;
                            self.toast("Saved API key removed",ToastKind::Success);
                            self.open_palette(mode);
                        }
                        _=>{}
                    }}
                }
            }
            PaletteMode::SubAgents => match i {
                0 => self.open_palette(PaletteMode::Settings),
                1 => self.edit_value(EditTarget::CreateSub,"New sub-agent","Unique ID: letters, digits, '-' or '_'; built-in worker with its own model and role",String::new()),
                _ => if let Some(profile) = self.preferences.sub_agents.get(i-2) { self.management.sub_agent=Some(profile.id.clone()); self.open_palette(PaletteMode::SubAgentSettings); },
            },
            PaletteMode::Skills => match i {
                0 => self.open_palette(PaletteMode::Settings),
                1 => self.edit_value(EditTarget::CreateSkill,"New skill","Unique ID: letters, digits, '-' or '_'; opens SKILL.md for editing",String::new()),
                2 => { self.reload_skills(); self.open_palette(mode); }
                _ => if let Some(skill) = self.skills.get(i-3) { self.management.skill=Some(skill.id.clone()); self.open_palette(PaletteMode::SkillActions); },
            },
            PaletteMode::SkillActions => {
                if i == 0 { self.open_palette(PaletteMode::Skills); return Ok(()); }
                let skill = self.management.skill.as_ref().and_then(|id| self.skills.iter().find(|s| &s.id == id)).cloned().ok_or_else(|| anyhow::anyhow!("Skill no longer exists"))?;
                match i {
                    1 => {
                        let mut prefs = self.preferences.clone();
                        prefs.disabled_skills.retain(|id| id != &skill.id);
                        if skill.enabled { prefs.disabled_skills.push(skill.id); }
                        self.save_preferences(prefs)?; self.open_palette(mode);
                    }
                    2 => self.open_file(&skill.path),
                    3 => {
                        let mut prefs = self.preferences.clone();
                        if prefs.agent.skills.contains(&skill.id) { prefs.agent.skills.retain(|id| id != &skill.id); }
                        else { prefs.agent.skills.push(skill.id); }
                        self.save_preferences(prefs)?; self.open_palette(mode);
                    }
                    4 => { if !skill.workspace { bail!("Global skills can only be disabled here"); } self.open_palette(PaletteMode::ConfirmRemoveSkill); }
                    _ => {}
                }
            }
            PaletteMode::PluginActions => {
                if i == 0 { self.open_palette(PaletteMode::Plugins); return Ok(()); }
                let pi = self.management.plugin.ok_or_else(|| anyhow::anyhow!("Plugin not selected"))?;
                let plugin = self.plugins.plugins.get(pi).cloned().ok_or_else(|| anyhow::anyhow!("Plugin no longer exists"))?;
                match i {
                    1 => { self.cancel_automation(); self.plugins.try_set_enabled(pi,!plugin.enabled)?; self.open_palette(mode); }
                    2 => { if !plugin.enabled || !plugin.runnable() { bail!("{}",plugin.status()); } self.open_palette(PaletteMode::PluginCommands); }
                    3 => {
                        let mut prefs=self.preferences.clone();
                        if prefs.agent.denied_plugins.contains(&plugin.name) { prefs.agent.denied_plugins.retain(|n| n != &plugin.name); }
                        else { prefs.agent.denied_plugins.push(plugin.name); }
                        self.save_preferences(prefs)?; self.open_palette(mode);
                    }
                    4 => { let native=plugin.dir.join("plugin.json"); self.open_file(&if native.exists() { native } else { plugin.dir.join("package.json") }); }
                    _ => {}
                }
            }
            PaletteMode::PluginCommands => {
                if i==0 { self.open_palette(PaletteMode::PluginActions); }
                else if let Some(pi)=self.management.plugin { self.run_plugin(pi,i-1); }
            }
            PaletteMode::ConfirmRemoveSkill => {
                if i==1 {
                    let skill=self.management.skill.as_ref().and_then(|id| self.skills.iter().find(|s| &s.id==id)).cloned().ok_or_else(||anyhow::anyhow!("Skill not found"))?;
                    if self.editors.iter().any(|e| e.doc.path.as_ref()==Some(&skill.path) && e.doc.is_dirty()) { bail!("Save or discard the skill's unsaved edits before deleting it"); }
                    if self.agent.is_working() || self.automation.busy() { bail!("Stop the AI turn before deleting skills"); }
                    let previous = self.preferences.clone();
                    let mut prefs=self.preferences.clone();
                    prefs.agent.skills.retain(|id| id != &skill.id);
                    for profile in &mut prefs.sub_agents { profile.agent.skills.retain(|id| id != &skill.id); }
                    prefs.disabled_skills.retain(|id| id != &skill.id);
                    self.save_preferences(prefs)?;
                    if let Err(e) = crate::skills::remove(&self.explorer.root, &skill) {
                        let _ = self.save_preferences(previous);
                        return Err(e);
                    }
                    self.editors.retain(|e| e.doc.path.as_ref() != Some(&skill.path));
                    self.active = self.active.min(self.editors.len().saturating_sub(1));
                    self.reload_skills(); self.open_palette(PaletteMode::Skills);
                } else { self.open_palette(PaletteMode::SkillActions); }
            }
            PaletteMode::ConfirmRemoveSubAgent => {
                if i==1 {
                    let mut prefs=self.preferences.clone(); prefs.sub_agents.retain(|p|Some(&p.id)!=self.management.sub_agent.as_ref());
                    self.save_preferences(prefs)?; self.open_palette(PaletteMode::SubAgents);
                } else { self.open_palette(PaletteMode::SubAgentSettings); }
            }
            PaletteMode::Backends => match self.backend_rows().get(i).map(|r| r.id) {
                Some(BackendRowId::Back) => self.open_palette(PaletteMode::Settings),
                Some(BackendRowId::Jev) => self.edit_value(
                    EditTarget::Main(Field::JevUrl),
                    "Jev endpoint",
                    hint(Field::JevUrl),
                    self.preferences.agent.jev_url.clone(),
                ),
                Some(BackendRowId::Mcp) => {
                    self.reload_plugins_and_report();
                    self.open_palette(PaletteMode::Backends);
                }
                Some(BackendRowId::Embeddings) => self.edit_value(
                    EditTarget::EmbeddingModel,
                    "Embedding model",
                    "Hugging Face repo id or local directory; used for semantic search",
                    self.preferences.agent.embedding_model.clone(),
                ),
                Some(BackendRowId::Unattended) => self.toggle_automation()?,
                None => {}
            },
            PaletteMode::Input => self.accept_edit(input)?,
            _ => {}
        }
        Ok(())
    }

    fn accept_edit(&mut self, input: String) -> Result<()> {
        let edit = self
            .management
            .edit
            .clone()
            .ok_or_else(|| anyhow::anyhow!("No setting selected"))?;
        // Embedding prefixes keep their exact whitespace: a single space
        // is the documented "force no prefix" value, and a trailing space
        // in a real prefix is meaningful. Everything else is trimmed.
        let raw = input.clone();
        let input = input.trim();
        let return_mode = match edit.target {
            EditTarget::EmbeddingModel => {
                let mut prefs = self.preferences.clone();
                prefs.agent.embedding_model = input.to_string();
                self.save_preferences(prefs)?;
                self.toast(
                    format!(
                        "Semantic search model: {}",
                        if input.is_empty() { "default" } else { input }
                    ),
                    ToastKind::Success,
                );
                self.open_palette(PaletteMode::Backends);
                return Ok(());
            }
            EditTarget::RenameSymbol { word, line, .. } => {
                self.management.edit = None;
                self.apply_rename(&word, input, line)?;
                return Ok(());
            }
            EditTarget::ExplorerNewFile { dir } => {
                self.management.edit = None;
                self.explorer_create(&dir, input, false);
                return Ok(());
            }
            EditTarget::ExplorerNewFolder { dir } => {
                self.management.edit = None;
                self.explorer_create(&dir, input, true);
                return Ok(());
            }
            EditTarget::ExplorerRename { path } => {
                self.management.edit = None;
                self.explorer_rename(&path, input);
                return Ok(());
            }
            EditTarget::Ludicrous(id) => {
                self.management.edit = None;
                self.ludicrous_run(&id, input);
                return Ok(());
            }
            EditTarget::ScmCommit => {
                self.management.edit = None;
                self.scm_commit_with(input);
                return Ok(());
            }
            EditTarget::ScmCreateBranch => {
                self.management.edit = None;
                self.scm_create_branch_named(input);
                return Ok(());
            }
            EditTarget::MacroSaveLast => {
                self.management.edit = None;
                self.macro_save_last_named(input);
                return Ok(());
            }
            EditTarget::BreakpointCondition { path, line } => {
                self.management.edit = None;
                self.breakpoint_condition_set(&path, line, input);
                return Ok(());
            }
            EditTarget::DebugEvaluate => {
                self.management.edit = None;
                self.debug_evaluate_expr(input);
                return Ok(());
            }
            EditTarget::WorkspaceRename { old } => {
                self.management.edit = None;
                self.workspace_rename_preview(&old, input);
                return Ok(());
            }
            EditTarget::DataTableQuery => {
                self.management.edit = None;
                self.data_table_query_sql(input);
                return Ok(());
            }
            EditTarget::DataTablePivot => {
                self.management.edit = None;
                self.data_table_pivot_spec(input);
                return Ok(());
            }
            EditTarget::MacroRepeat => {
                self.management.edit = None;
                self.macro_repeat_n(input);
                return Ok(());
            }
            EditTarget::ProfileSave => {
                self.management.edit = None;
                self.profile_save_named(input);
                return Ok(());
            }
            EditTarget::FoldToLevel => {
                self.management.edit = None;
                self.fold_to_level(input);
                return Ok(());
            }
            EditTarget::KeybindingRecord { keys } => {
                self.management.edit = None;
                self.keybinding_record_bind(&keys, input);
                return Ok(());
            }
            EditTarget::CollabComment => {
                self.management.edit = None;
                self.collab_comment_add(input);
                return Ok(());
            }
            EditTarget::HttpAssertion => {
                self.management.edit = None;
                self.http_assertions_run(input);
                return Ok(());
            }
            EditTarget::DebugWatchAdd => {
                self.management.edit = None;
                self.debug_watch_add(input);
                return Ok(());
            }
            EditTarget::DebugConsoleInput => {
                self.management.edit = None;
                self.debug_console_submit(input);
                return Ok(());
            }
            EditTarget::RemoteConnect => {
                self.management.edit = None;
                self.remote_connect_target(input);
                return Ok(());
            }
            EditTarget::CreateSkill => {
                if self.skills.iter().any(|s| s.id == input) {
                    bail!("A skill with that ID already exists");
                }
                let path = crate::skills::create(&self.explorer.root, input)?;
                self.reload_skills();
                self.open_file(&path);
                self.management.edit = None;
                return Ok(());
            }
            target => {
                // Only the profile/field edits below need a draft of the
                // preferences; every target above returns early and never
                // pays for the clone.
                let mut prefs = self.preferences.clone();
                let mode = match target {
                    EditTarget::CreateSub => {
                        if !config::valid_id(input)
                            || prefs.sub_agents.iter().any(|p| p.id == input)
                        {
                            bail!("Use a unique ID containing letters, digits, '-' or '_'");
                        }
                        prefs.sub_agents.push(SubAgentConfig {
                            id: input.into(),
                            name: input.replace('-', " "),
                            ..Default::default()
                        });
                        self.management.sub_agent = Some(input.into());
                        PaletteMode::SubAgentSettings
                    }
                    EditTarget::SubName(id) => {
                        let profile = prefs
                            .sub_agents
                            .iter_mut()
                            .find(|p| p.id == id)
                            .ok_or_else(|| anyhow::anyhow!("Profile not found"))?;
                        profile.name = input.into();
                        PaletteMode::SubAgentSettings
                    }
                    EditTarget::SubDescription(id) => {
                        let profile = prefs
                            .sub_agents
                            .iter_mut()
                            .find(|p| p.id == id)
                            .ok_or_else(|| anyhow::anyhow!("Profile not found"))?;
                        profile.description = input.into();
                        PaletteMode::SubAgentSettings
                    }
                    EditTarget::Main(field) => {
                        set_field(&mut prefs.agent, field, field_input(field, input, &raw))?;
                        PaletteMode::AgentSettings
                    }
                    EditTarget::Sub(id, field) => {
                        let profile = prefs
                            .sub_agents
                            .iter_mut()
                            .find(|p| p.id == id)
                            .ok_or_else(|| anyhow::anyhow!("Profile not found"))?;
                        set_field(&mut profile.agent, field, field_input(field, input, &raw))?;
                        PaletteMode::SubAgentSettings
                    }
                    EditTarget::Global(field) => {
                        set_global_field(&mut prefs, field, input)?;
                        PaletteMode::Settings
                    }
                    _ => unreachable!("every other target returned above"),
                };
                self.save_preferences(prefs)?;
                mode
            }
        };
        self.management.edit = None;
        self.open_palette(return_mode);
        Ok(())
    }
}

fn field_input<'a>(field: Field, trimmed: &'a str, raw: &'a str) -> &'a str {
    match field {
        Field::EmbeddingQueryPrefix | Field::EmbeddingPassagePrefix => raw,
        _ => trimmed,
    }
}

fn set_field(a: &mut AgentConfig, field: Field, input: &str) -> Result<()> {
    let onnx_before = a.onnx.clone();
    match field {
        Field::Backend => a.backend = input.into(),
        Field::Commands => {
            a.commands = match input.trim() {
                "ask" => CommandPolicy::Ask,
                "deny" => CommandPolicy::Deny,
                "risk_assessed" => CommandPolicy::RiskAssessed,
                "allow" => CommandPolicy::Allow,
                other => bail!("Unknown command policy {other}"),
            }
        }
        Field::Provider => a.set_provider(input)?,
        Field::MaxDepth => {
            a.max_agent_depth = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a depth from 1 to 3"))?
        }
        Field::Concurrency => {
            a.max_concurrent_tasks = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a concurrency limit from 1 to 32"))?
        }
        Field::StallTimeout => {
            a.stall_timeout_secs = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a stall timeout from 15 to 600 seconds"))?
        }
        Field::OutputTokens => {
            a.max_output_tokens = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter an output token budget from 256 to 16384"))?
        }
        Field::Command => a.command = input.into(),
        Field::Model => {
            // Local provider only: a custom server's model names are its
            // own business. An embedding encoder as the chat model can
            // never produce a first token — refuse it at save time.
            if matches!(a.provider.as_str(), "local" | "onnx" | "auto") {
                crate::local_server::check_model_roles(input, "").map_err(anyhow::Error::msg)?;
            }
            a.model = input.into();
        }
        Field::LocalEndpoint => {
            let endpoint = input.trim().trim_end_matches('/');
            if !(endpoint.is_empty()
                || endpoint.starts_with("https://")
                || endpoint.starts_with("http://"))
            {
                bail!("The local ONNX endpoint must start with http:// or https://");
            }
            a.local_endpoint = endpoint.into();
        }
        Field::Endpoint => {
            let endpoint = input.trim().trim_end_matches('/');
            if endpoint.is_empty() {
                // Clearing the URL must not strand a configuration that is
                // only custom because of that URL: `custom` without an
                // endpoint fails validation and blocks every later save.
                if a.provider == "custom" {
                    a.use_local();
                }
            } else {
                // Naming a server is choosing it: select the custom
                // provider and drop any remote lane model id.
                a.provider = "custom".into();
                if AgentConfig::remote_model_id(&a.model) {
                    a.model.clear();
                }
            }
            a.endpoint = endpoint.into();
        }
        Field::ApiKeyEnv => a.api_key_env = input.into(),
        Field::Instructions => a.instructions = input.into(),
        Field::MaxSteps => {
            a.max_steps = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a step budget from 1 to 10000"))?
        }
        Field::OnnxPreset => a.onnx.apply_preset(input)?,
        Field::OnnxProviders => {
            a.onnx.execution_providers = if input.trim().eq_ignore_ascii_case("auto") {
                Vec::new()
            } else {
                csv(input).iter().map(|p| p.to_ascii_lowercase()).collect()
            };
        }
        Field::OnnxPrecision => a.onnx.precision = input.trim().to_ascii_lowercase(),
        Field::OnnxThreads => {
            a.onnx.intra_threads = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a thread count (0 = physical cores)"))?
        }
        Field::OnnxContext => {
            a.onnx.context_length = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a context length (0 = model max)"))?
        }
        Field::OnnxTemperature => {
            a.onnx.temperature = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a temperature from 0 to 2"))?
        }
        Field::OnnxTopP => {
            a.onnx.top_p = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter top-p from 0 to 1"))?
        }
        Field::OnnxTopK => {
            a.onnx.top_k = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter top-k (0 = off)"))?
        }
        Field::OnnxMinP => {
            a.onnx.min_p = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter min-p from 0 to 1"))?
        }
        Field::OnnxDraftModel => {
            // The draft model generates tokens too; an encoder there is
            // the same mix-up as in the chat model field.
            crate::local_server::check_model_roles(input, "").map_err(anyhow::Error::msg)?;
            a.onnx.draft_model = input.into();
        }
        Field::EmbeddingPooling => a.onnx.embedding_pooling = input.trim().to_ascii_lowercase(),
        Field::AllowedPlugins => a.allowed_plugins = csv(input),
        Field::Skills => a.skills = csv(input),
        Field::MaxDelegations => {
            a.max_delegations = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a delegation budget from 1 to 64"))?
        }
        Field::Timeout => {
            a.task_timeout_secs = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a timeout in seconds"))?
        }
        Field::AutoAllowThreshold => {
            a.auto_allow_threshold = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter an auto-allow threshold from 0 to 1"))?
        }
        Field::BlockThreshold => {
            a.block_threshold = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a block threshold from 0 to 1"))?
        }
        Field::ShellCommand => a.shell_command = input.into(),
        Field::PythonCommand => a.python_command = input.into(),
        Field::JevUrl => a.jev_url = input.into(),
        Field::DeniedPlugins => a.denied_plugins = csv(input),
        Field::EmbeddingModel => {
            crate::local_server::check_model_roles("", input).map_err(anyhow::Error::msg)?;
            a.embedding_model = input.into();
        }
        Field::OnnxDeviceId => {
            a.onnx.device_id = if input.trim().is_empty() {
                None
            } else {
                Some(input.trim().parse().map_err(|_| {
                    anyhow::anyhow!("Enter a device index, or empty for the provider default")
                })?)
            }
        }
        Field::OnnxInterThreads => {
            a.onnx.inter_threads = input.parse().map_err(|_| {
                anyhow::anyhow!("Enter an inter-op thread count (0 = runtime default)")
            })?
        }
        Field::OnnxGraphOptimization => {
            a.onnx.graph_optimization = input.trim().to_ascii_lowercase()
        }
        Field::OnnxSpinDuration => {
            a.onnx.spin_duration_us = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a spin duration in microseconds"))?
        }
        Field::OnnxThreadAffinity => a.onnx.thread_affinity = input.into(),
        Field::OnnxProfiling => a.onnx.profiling = input.into(),
        Field::OnnxChunkedPrefill => {
            a.onnx.chunked_prefill_tokens = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a prefill chunk size (0 = single prefill)"))?
        }
        Field::OnnxPrefixCacheEntries => {
            a.onnx.prefix_cache_entries = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a prefix cache entry count"))?
        }
        Field::OnnxPrefixCacheMb => {
            a.onnx.prefix_cache_mb = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a prefix cache size in MiB"))?
        }
        Field::OnnxRepetitionPenalty => {
            a.onnx.repetition_penalty = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a repetition penalty from 0.5 to 2"))?
        }
        Field::OnnxFrequencyPenalty => {
            a.onnx.frequency_penalty = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a frequency penalty from -2 to 2"))?
        }
        Field::OnnxPresencePenalty => {
            a.onnx.presence_penalty = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a presence penalty from -2 to 2"))?
        }
        Field::OnnxSeed => {
            a.onnx.seed =
                if input.trim().is_empty() {
                    None
                } else {
                    Some(input.trim().parse().map_err(|_| {
                        anyhow::anyhow!("Enter a seed, or empty for random sampling")
                    })?)
                }
        }
        Field::OnnxSpeculativeTokens => {
            a.onnx.speculative_tokens = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter speculative tokens per step"))?
        }
        Field::EmbeddingQueryPrefix => {
            a.onnx.embedding_query_prefix = if input.is_empty() {
                None
            } else {
                Some(input.into())
            }
        }
        Field::EmbeddingPassagePrefix => {
            a.onnx.embedding_passage_prefix = if input.is_empty() {
                None
            } else {
                Some(input.into())
            }
        }
        Field::EmbeddingDimensions => {
            a.onnx.embedding_dimensions = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter embedding dimensions (0 = full width)"))?
        }
        Field::EmbeddingBatchTokens => {
            a.onnx.embedding_batch_tokens = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter an embedding batch token budget"))?
        }
        Field::EmbeddingMaxLength => {
            a.onnx.embedding_max_length = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter an embedding max length"))?
        }
        Field::RerankModel => a.onnx.rerank_model = input.into(),
        Field::OnnxTimerResolution => {
            a.onnx.memory.timer_resolution_ms = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a timer resolution in ms (0 = OS default)"))?
        }
        Field::OnnxMaxLockedMb => {
            a.onnx.memory.max_locked_mb = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a locked-memory cap in MiB (0 = automatic)"))?
        }
        Field::RetrievalMmrLambda => {
            a.retrieval.mmr_lambda = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter an MMR lambda from 0 to 1"))?
        }
        Field::RetrievalChunkBytes => {
            a.retrieval.chunk_bytes = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a chunk size in bytes"))?
        }
        Field::RetrievalChunkOverlapLines => {
            a.retrieval.chunk_overlap_lines = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter chunk overlap lines"))?
        }
        Field::RetrievalMinScore => {
            a.retrieval.min_score = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a minimum score from -1 to 1"))?
        }
        Field::RetrievalMaxHitsPerFile => {
            a.retrieval.max_hits_per_file = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter max hits per file"))?
        }
        Field::RetrievalAgentContextBytes => {
            a.retrieval.agent_context_bytes = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a retrieved-context byte budget"))?
        }
        _ => bail!("This setting is a toggle"),
    }
    // Editing any advanced ONNX knob by hand means the runtime mode is
    // no longer the named preset: label it custom (knobs stay as set).
    if !matches!(field, Field::OnnxPreset) && a.onnx != onnx_before {
        a.onnx.preset = "custom".into();
    }
    Ok(())
}

// ============================================================ dropdowns
// Every settings field is classified by kind; enum-like fields open a
// selectable dropdown instead of asking the user to type a magic string.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FieldKind {
    Bool,
    Enum,
    MultiEnum,
    Number {
        min: f64,
        max: f64,
        step: f64,
        float: bool,
    },
    Text,
    CsvList,
    OptionText,
    OptionNumber,
}

#[derive(Clone)]
pub struct PickerOption {
    pub value: String,
    pub label: String,
    pub description: String,
}

#[derive(Clone)]
pub struct PickerState {
    pub title: String,
    pub options: Vec<PickerOption>,
    pub multi: bool,
    pub checked: Vec<bool>,
    pub current: String,
    pub(crate) target: EditTarget,
    pub return_mode: PaletteMode,
}

fn opt(value: &str, label: &str, description: &str) -> PickerOption {
    PickerOption {
        value: value.into(),
        label: label.into(),
        description: description.into(),
    }
}

/// Dropdown options for an agent field, or `None` for free-form fields.
/// Every string `validate()` restricts to a fixed set is listed here.
fn field_options(field: Field, available: &[crate::agent::AgentSpec]) -> Option<Vec<PickerOption>> {
    Some(match field {
        Field::Backend => {
            let mut options = vec![
                opt(
                    "builtin",
                    "builtin — termed's own agent",
                    "In-process agent; provider/model configured below (default)",
                ),
                opt(
                    "auto",
                    "auto — first available agent",
                    "Use the first detected external ACP agent, else built-in",
                ),
                opt(
                    "custom",
                    "custom — ACP command below",
                    "Run the Custom ACP command as the agent",
                ),
            ];
            for spec in available.iter().filter(|s| !s.builtin) {
                options.push(opt(
                    &spec.name,
                    &format!("{} — detected ACP agent", spec.name),
                    if spec.free {
                        "Detected on this machine; free, no account"
                    } else {
                        "Detected on this machine; may need sign-in"
                    },
                ));
            }
            options
        }
        Field::Provider => vec![
            opt(
                "local",
                "local — on-device ONNX (default)",
                "Built-in local inference server; no key, no network",
            ),
            opt(
                "custom",
                "custom — API endpoint below",
                "OpenAI-compatible endpoint from API base URL + key env var",
            ),
            opt(
                "auto",
                "auto — inherit / detect",
                "Sub-agents inherit the parent provider; main agent detects",
            ),
            opt(
                "onnx",
                "onnx — alias of local",
                "Same as local (legacy spelling)",
            ),
        ],
        Field::Commands => vec![
            opt(
                "ask",
                "ask — approve each command (default)",
                "Permission card before any shell command runs",
            ),
            opt(
                "risk_assessed",
                "risk_assessed — auto-allow low risk",
                "Jev/heuristic risk score decides; risky commands still ask",
            ),
            opt(
                "deny",
                "deny — no shell commands",
                "The agent cannot run commands at all",
            ),
            opt(
                "allow",
                "allow — never ask",
                "Run everything the risk policy does not block",
            ),
        ],
        Field::OnnxPreset => crate::config::OnnxConfig::PRESETS
            .iter()
            .map(|(name, description)| opt(name, name, description))
            .collect(),
        Field::OnnxPrecision => vec![
            opt(
                "auto",
                "auto (default)",
                "Pick from the model files present",
            ),
            opt(
                "q4",
                "q4",
                "4-bit quantized weights; smallest, fastest on CPU",
            ),
            opt(
                "q4f16",
                "q4f16",
                "4-bit weights, fp16 activations; good GPU default",
            ),
            opt("int8", "int8", "8-bit integer quantization"),
            opt("q8", "q8", "8-bit quantized (dynamic)"),
            opt("fp16", "fp16", "Half precision; GPU"),
            opt("fp32", "fp32", "Full precision; largest and slowest"),
        ],
        Field::OnnxGraphOptimization => vec![
            opt(
                "all",
                "all (default)",
                "Every ONNX Runtime graph optimization",
            ),
            opt(
                "extended",
                "extended",
                "Extended optimizations, no layout transforms",
            ),
            opt("basic", "basic", "Basic constant folding only"),
            opt("disabled", "disabled", "No graph optimization (debugging)"),
        ],
        Field::EmbeddingPooling => vec![
            opt(
                "auto",
                "auto (default)",
                "From the model config (mean for BGE-style models)",
            ),
            opt("mean", "mean", "Average token embeddings"),
            opt("cls", "cls", "Use the [CLS] token embedding"),
            opt("last", "last", "Use the last token embedding"),
        ],
        Field::OnnxProviders => [
            ("cuda", "NVIDIA CUDA GPU"),
            ("directml", "DirectML (Windows GPU)"),
            ("coreml", "Apple CoreML"),
            ("migraphx", "AMD MIGraphX"),
            ("rocm", "AMD ROCm"),
            ("openvino", "Intel OpenVINO"),
            ("qnn", "Qualcomm QNN NPU"),
            ("xnnpack", "XNNPACK CPU kernels"),
            ("cpu", "Plain CPU"),
        ]
        .iter()
        .map(|(v, d)| opt(v, v, d))
        .collect(),
        _ => return None,
    })
}

fn global_options(field: GlobalField) -> Option<Vec<PickerOption>> {
    Some(match field {
        GlobalField::ImageProtocol => vec![
            opt("", "auto — detect (default)", "Detect from the terminal"),
            opt("kitty", "kitty", "Kitty graphics protocol"),
            opt("iterm2", "iterm2", "iTerm2 inline images"),
            opt(
                "quadrant",
                "quadrant",
                "Quadrant block characters (2x2 per cell)",
            ),
            opt("half-block", "half-block", "Half-block characters"),
            opt("none", "none", "No image rendering"),
        ],
        GlobalField::IntelRustCheck => vec![
            opt(
                "clippy",
                "clippy (default)",
                "rust-analyzer runs cargo clippy on save",
            ),
            opt("check", "check", "rust-analyzer runs cargo check on save"),
            opt("none", "none", "No check command on save"),
        ],
        GlobalField::LudicrousRouting => vec![
            opt(
                "local-first",
                "local-first",
                "Prefer the free local model; custom only when needed",
            ),
            opt(
                "balanced",
                "balanced (default)",
                "Route by predicted cost/latency/quality",
            ),
            opt(
                "quality-first",
                "quality-first",
                "Prefer the strongest custom model within budget",
            ),
        ],
        GlobalField::WordWrap | GlobalField::Toolbar | GlobalField::Truecolor => vec![
            opt(
                "",
                "automatic (default)",
                "Decide from layout/terminal detection",
            ),
            opt("on", "on", "Always on"),
            opt("off", "off", "Always off"),
        ],
        _ => return None,
    })
}

/// Hint shown in the footer / edit popup: the field's own description
/// plus its default and, for numbers, the valid range. Guaranteed to
/// mention the default so no setting is a bare magic value.
pub(crate) fn field_hint(field: Field) -> String {
    let default = value(field, &AgentConfig::default());
    let default = if default.is_empty() {
        "(empty)".into()
    } else {
        default
    };
    let range = match field_kind(field) {
        FieldKind::Number { min, max, .. } => format!(" Range {min}–{max}; ↑↓ steps."),
        FieldKind::CsvList => " Comma-separated list, e.g. one, two.".into(),
        FieldKind::OptionText | FieldKind::OptionNumber => " Empty = automatic/none.".into(),
        FieldKind::Enum | FieldKind::MultiEnum => " Enter opens a dropdown.".into(),
        _ => String::new(),
    };
    format!("{} Default: {default}.{range}", hint(field))
}

pub(crate) fn global_field_hint(field: GlobalField) -> String {
    let default = global_value(field, &Preferences::default());
    let default = if default.is_empty() {
        "(empty)".into()
    } else {
        default
    };
    let range = match global_kind(field) {
        FieldKind::Number { min, max, .. } => format!(" Range {min}–{max}; ↑↓ steps."),
        FieldKind::CsvList => " Comma-separated list, e.g. one, two.".into(),
        FieldKind::OptionText | FieldKind::OptionNumber => " Empty = automatic/none.".into(),
        FieldKind::Enum | FieldKind::MultiEnum => " Enter opens a dropdown.".into(),
        _ => String::new(),
    };
    format!("{} Default: {default}.{range}", global_hint(field))
}

/// Every registered field with its kind and composed hint, for tests and
/// documentation. (label, config path, kind, hint)
pub fn field_catalog() -> Vec<(&'static str, &'static str, FieldKind, String)> {
    FIELDS
        .iter()
        .map(|&(field, label, path)| (label, path, field_kind(field), field_hint(field)))
        .collect()
}

pub fn global_field_catalog() -> Vec<(&'static str, &'static str, FieldKind, String)> {
    GLOBAL_FIELDS
        .iter()
        .map(|&(field, label, path)| (label, path, global_kind(field), global_field_hint(field)))
        .collect()
}

impl App {
    fn open_picker(&mut self, picker: PickerState) {
        let current = picker
            .options
            .iter()
            .position(|o| o.value == picker.current)
            .unwrap_or(0);
        self.management.picker = Some(picker);
        self.open_palette(PaletteMode::OptionPicker);
        if let Some(p) = &mut self.palette {
            p.selected = current;
        }
    }

    /// Accept a dropdown row. Multi-select toggles in place; the final
    /// "Done" row (index == options.len()) applies the checked set.
    pub(crate) fn picker_accept(&mut self, index: usize) {
        let Some(mut picker) = self.management.picker.clone() else {
            return;
        };
        if picker.multi && index < picker.options.len() {
            picker.checked[index] = !picker.checked[index];
            self.management.picker = Some(picker);
            self.open_palette(PaletteMode::OptionPicker);
            if let Some(p) = &mut self.palette {
                p.selected = index;
            }
            return;
        }
        let value = if picker.multi {
            picker
                .options
                .iter()
                .zip(&picker.checked)
                .filter(|(_, checked)| **checked)
                .map(|(o, _)| o.value.clone())
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            match picker.options.get(index) {
                Some(option) => option.value.clone(),
                None => return,
            }
        };
        self.management.picker = None;
        self.management.edit = Some(Edit {
            title: picker.title.clone(),
            hint: String::new(),
            value: value.clone(),
            secret: false,
            target: picker.target.clone(),
        });
        if let Err(e) = self.accept_edit(value) {
            self.toast(crate::app::human_error(&e), ToastKind::Error);
            self.open_palette(picker.return_mode);
        }
    }

    pub(crate) fn picker_cancel(&mut self) {
        if let Some(picker) = self.management.picker.take() {
            self.open_palette(picker.return_mode);
        } else {
            self.palette = None;
        }
    }

    /// ↑↓ stepping for numeric edit popups; returns true when handled.
    pub(crate) fn step_numeric_edit(&mut self, up: bool) -> bool {
        let Some(edit) = &self.management.edit else {
            return false;
        };
        let kind = match &edit.target {
            EditTarget::Main(field) | EditTarget::Sub(_, field) => field_kind(*field),
            EditTarget::Global(field) => global_kind(*field),
            _ => return false,
        };
        let FieldKind::Number {
            min,
            max,
            step,
            float,
        } = kind
        else {
            return false;
        };
        let Some(p) = &mut self.palette else {
            return false;
        };
        let current: f64 = p.input.trim().parse().unwrap_or(min);
        let next = (current + if up { step } else { -step }).clamp(min, max);
        p.input = if float {
            let text = format!("{next:.4}");
            text.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            format!("{}", next.round() as i64)
        };
        p.cursor = p.input.chars().count();
        p.input_selected = false;
        true
    }
}
fn field_kind(field: Field) -> FieldKind {
    match field {
        Field::Backend => FieldKind::Enum,
        Field::Command => FieldKind::Text,
        Field::Provider => FieldKind::Enum,
        Field::Model => FieldKind::Text,
        Field::Endpoint => FieldKind::Text,
        Field::LocalEndpoint => FieldKind::Text,
        Field::ApiKeyEnv => FieldKind::Text,
        Field::Instructions => FieldKind::Text,
        Field::MaxSteps => FieldKind::Number {
            min: 1.0,
            max: 10000.0,
            step: 10.0,
            float: false,
        },
        Field::ReadOnly => FieldKind::Bool,
        Field::Commands => FieldKind::Enum,
        Field::AutoAllowThreshold => FieldKind::Number {
            min: 0.0,
            max: 1.0,
            step: 0.05,
            float: true,
        },
        Field::BlockThreshold => FieldKind::Number {
            min: 0.0,
            max: 1.0,
            step: 0.05,
            float: true,
        },
        Field::ShellCommand => FieldKind::Text,
        Field::PythonCommand => FieldKind::Text,
        Field::JevUrl => FieldKind::Text,
        Field::Plugins => FieldKind::Bool,
        Field::AllowedPlugins => FieldKind::CsvList,
        Field::DeniedPlugins => FieldKind::CsvList,
        Field::Skills => FieldKind::CsvList,
        Field::SubAgents => FieldKind::Bool,
        Field::MaxDelegations => FieldKind::Number {
            min: 1.0,
            max: 64.0,
            step: 1.0,
            float: false,
        },
        Field::Timeout => FieldKind::Number {
            min: 10.0,
            max: 1800.0,
            step: 10.0,
            float: false,
        },
        Field::MaxDepth => FieldKind::Number {
            min: 1.0,
            max: 3.0,
            step: 1.0,
            float: false,
        },
        Field::Concurrency => FieldKind::Number {
            min: 1.0,
            max: 32.0,
            step: 1.0,
            float: false,
        },
        Field::StallTimeout => FieldKind::Number {
            min: 15.0,
            max: 600.0,
            step: 5.0,
            float: false,
        },
        Field::GeneratedTools => FieldKind::Bool,
        Field::OutputTokens => FieldKind::Number {
            min: 256.0,
            max: 16384.0,
            step: 256.0,
            float: false,
        },
        Field::AutoContext => FieldKind::Bool,
        Field::EmbeddingModel => FieldKind::Text,
        Field::OnnxPreset => FieldKind::Enum,
        Field::OnnxProviders => FieldKind::MultiEnum,
        Field::OnnxDeviceId => FieldKind::OptionNumber,
        Field::OnnxPrecision => FieldKind::Enum,
        Field::OnnxThreads => FieldKind::Number {
            min: 0.0,
            max: 256.0,
            step: 1.0,
            float: false,
        },
        Field::OnnxInterThreads => FieldKind::Number {
            min: 0.0,
            max: 256.0,
            step: 1.0,
            float: false,
        },
        Field::OnnxGraphOptimization => FieldKind::Enum,
        Field::OnnxOptimizedCache => FieldKind::Bool,
        Field::OnnxEpContextCache => FieldKind::Bool,
        Field::OnnxAllowSpinning => FieldKind::Bool,
        Field::OnnxSpinDuration => FieldKind::Number {
            min: 0.0,
            max: 100000.0,
            step: 100.0,
            float: false,
        },
        Field::OnnxThreadAffinity => FieldKind::Text,
        Field::OnnxMemoryPattern => FieldKind::Bool,
        Field::OnnxCpuArena => FieldKind::Bool,
        Field::OnnxDenormalAsZero => FieldKind::Bool,
        Field::OnnxPrepacking => FieldKind::Bool,
        Field::OnnxDeterministic => FieldKind::Bool,
        Field::OnnxProfiling => FieldKind::Text,
        Field::OnnxWarmup => FieldKind::Bool,
        Field::OnnxContext => FieldKind::Number {
            min: 0.0,
            max: 1048576.0,
            step: 1024.0,
            float: false,
        },
        Field::OnnxChunkedPrefill => FieldKind::Number {
            min: 0.0,
            max: 65536.0,
            step: 128.0,
            float: false,
        },
        Field::OnnxPrefixCache => FieldKind::Bool,
        Field::OnnxPrefixCacheEntries => FieldKind::Number {
            min: 0.0,
            max: 1024.0,
            step: 1.0,
            float: false,
        },
        Field::OnnxPrefixCacheMb => FieldKind::Number {
            min: 0.0,
            max: 65536.0,
            step: 16.0,
            float: false,
        },
        Field::OnnxTemperature => FieldKind::Number {
            min: 0.0,
            max: 2.0,
            step: 0.1,
            float: true,
        },
        Field::OnnxTopP => FieldKind::Number {
            min: 0.0,
            max: 1.0,
            step: 0.05,
            float: true,
        },
        Field::OnnxTopK => FieldKind::Number {
            min: 0.0,
            max: 100000.0,
            step: 1.0,
            float: false,
        },
        Field::OnnxMinP => FieldKind::Number {
            min: 0.0,
            max: 1.0,
            step: 0.05,
            float: true,
        },
        Field::OnnxRepetitionPenalty => FieldKind::Number {
            min: 0.5,
            max: 2.0,
            step: 0.05,
            float: true,
        },
        Field::OnnxFrequencyPenalty => FieldKind::Number {
            min: -2.0,
            max: 2.0,
            step: 0.1,
            float: true,
        },
        Field::OnnxPresencePenalty => FieldKind::Number {
            min: -2.0,
            max: 2.0,
            step: 0.1,
            float: true,
        },
        Field::OnnxSeed => FieldKind::OptionNumber,
        Field::OnnxDraftModel => FieldKind::Text,
        Field::OnnxSpeculativeTokens => FieldKind::Number {
            min: 0.0,
            max: 32.0,
            step: 1.0,
            float: false,
        },
        Field::EmbeddingPooling => FieldKind::Enum,
        Field::EmbeddingQueryPrefix => FieldKind::OptionText,
        Field::EmbeddingPassagePrefix => FieldKind::OptionText,
        Field::EmbeddingDimensions => FieldKind::Number {
            min: 0.0,
            max: 8192.0,
            step: 64.0,
            float: false,
        },
        Field::EmbeddingBatchTokens => FieldKind::Number {
            min: 128.0,
            max: 1048576.0,
            step: 1024.0,
            float: false,
        },
        Field::EmbeddingMaxLength => FieldKind::Number {
            min: 16.0,
            max: 8192.0,
            step: 64.0,
            float: false,
        },
        Field::RerankModel => FieldKind::Text,
        Field::OnnxAdminHacks => FieldKind::Bool,
        Field::OnnxLockWeights => FieldKind::Bool,
        Field::OnnxLargePages => FieldKind::Bool,
        Field::OnnxMmapWeights => FieldKind::Bool,
        Field::OnnxSharedMemoryIpc => FieldKind::Bool,
        Field::OnnxPCorePinning => FieldKind::Bool,
        Field::OnnxPriorityBoost => FieldKind::Bool,
        Field::OnnxTimerResolution => FieldKind::Number {
            min: 0.0,
            max: 15.0,
            step: 1.0,
            float: false,
        },
        Field::OnnxNumaAware => FieldKind::Bool,
        Field::OnnxGpuPinnedMemory => FieldKind::Bool,
        Field::OnnxPrefetch => FieldKind::Bool,
        Field::OnnxProtectIndexAndCache => FieldKind::Bool,
        Field::OnnxMaxLockedMb => FieldKind::Number {
            min: 0.0,
            max: 1048576.0,
            step: 256.0,
            float: false,
        },
        Field::RetrievalHybrid => FieldKind::Bool,
        Field::RetrievalMmrLambda => FieldKind::Number {
            min: 0.0,
            max: 1.0,
            step: 0.05,
            float: true,
        },
        Field::RetrievalPersistIndex => FieldKind::Bool,
        Field::RetrievalChunkBytes => FieldKind::Number {
            min: 128.0,
            max: 65536.0,
            step: 128.0,
            float: false,
        },
        Field::RetrievalChunkOverlapLines => FieldKind::Number {
            min: 0.0,
            max: 64.0,
            step: 1.0,
            float: false,
        },
        Field::RetrievalMinScore => FieldKind::Number {
            min: -1.0,
            max: 1.0,
            step: 0.05,
            float: true,
        },
        Field::RetrievalMaxHitsPerFile => FieldKind::Number {
            min: 0.0,
            max: 1000.0,
            step: 1.0,
            float: false,
        },
        Field::RetrievalAgentContext => FieldKind::Bool,
        Field::RetrievalAgentContextBytes => FieldKind::Number {
            min: 0.0,
            max: 1048576.0,
            step: 1024.0,
            float: false,
        },
    }
}
fn global_kind(field: GlobalField) -> FieldKind {
    match field {
        GlobalField::Theme => FieldKind::Enum,
        GlobalField::Minimap => FieldKind::Bool,
        GlobalField::Whitespace => FieldKind::Bool,
        GlobalField::IndentGuides => FieldKind::Bool,
        GlobalField::LineNumbers => FieldKind::Bool,
        GlobalField::WordWrap => FieldKind::Enum,
        GlobalField::Toolbar => FieldKind::Enum,
        GlobalField::NerdFont => FieldKind::Bool,
        GlobalField::Mobile => FieldKind::Bool,
        GlobalField::Truecolor => FieldKind::Enum,
        GlobalField::DpiScale => FieldKind::Number {
            min: 1.0,
            max: 4.0,
            step: 0.25,
            float: true,
        },
        GlobalField::ImageProtocol => FieldKind::Enum,
        GlobalField::CellPixels => FieldKind::Text,
        GlobalField::SearchMaxResults => FieldKind::Number {
            min: 1.0,
            max: 100000.0,
            step: 100.0,
            float: false,
        },
        GlobalField::SearchIgnoreBinary => FieldKind::Bool,
        GlobalField::DisabledSkills => FieldKind::CsvList,
        GlobalField::AutofixEnabled => FieldKind::Bool,
        GlobalField::AutofixApplyHighConfidence => FieldKind::Bool,
        GlobalField::AutofixMaxFileBytes => FieldKind::Number {
            min: 1.0,
            max: 1073741824.0,
            step: 1024.0,
            float: false,
        },
        GlobalField::AutofixMaxProposals => FieldKind::Number {
            min: 1.0,
            max: 10000.0,
            step: 1.0,
            float: false,
        },
        GlobalField::AguiPort => FieldKind::OptionNumber,
        GlobalField::IntelEnabled => FieldKind::Bool,
        GlobalField::IntelServers => FieldKind::Text,
        GlobalField::IntelCompletionAuto => FieldKind::Bool,
        GlobalField::IntelTriggerChars => FieldKind::Text,
        GlobalField::IntelMaxItems => FieldKind::Number {
            min: 1.0,
            max: 1000.0,
            step: 10.0,
            float: false,
        },
        GlobalField::IntelSnippets => FieldKind::Bool,
        GlobalField::IntelHover => FieldKind::Bool,
        GlobalField::IntelDiagnostics => FieldKind::Bool,
        GlobalField::IntelDiagUnderline => FieldKind::Bool,
        GlobalField::IntelDiagGutter => FieldKind::Bool,
        GlobalField::IntelInlayHints => FieldKind::Bool,
        GlobalField::IntelSemanticTokens => FieldKind::Bool,
        GlobalField::IntelSignatureHelp => FieldKind::Bool,
        GlobalField::IntelFormatOnSave => FieldKind::Bool,
        GlobalField::IntelRustAllFeatures => FieldKind::Bool,
        GlobalField::IntelRustFeatures => FieldKind::CsvList,
        GlobalField::IntelRustCheck => FieldKind::Enum,
        GlobalField::IntelRustProcMacro => FieldKind::Bool,
        GlobalField::IntelRustAutoimport => FieldKind::Bool,
        GlobalField::IntelRustPostfix => FieldKind::Bool,
        GlobalField::IntelCargoCompletion => FieldKind::Bool,
        GlobalField::IntelCargoTtl => FieldKind::Number {
            min: 0.0,
            max: 8760.0,
            step: 1.0,
            float: false,
        },
        GlobalField::RestoreSession => FieldKind::Bool,
        GlobalField::AutosaveFocusLoss => FieldKind::Bool,
        GlobalField::MouseWheelLines => FieldKind::Number {
            min: 1.0,
            max: 20.0,
            step: 1.0,
            float: false,
        },
        GlobalField::AiMenus => FieldKind::Bool,
        GlobalField::AiMenuCap => FieldKind::Number {
            min: 1.0,
            max: 24.0,
            step: 1.0,
            float: false,
        },
        GlobalField::StickyScroll => FieldKind::Bool,
        GlobalField::LudicrousEnabled => FieldKind::Bool,
        GlobalField::LudicrousDisabled => FieldKind::CsvList,
        GlobalField::LudicrousRouting => FieldKind::Enum,
        GlobalField::LudicrousBudgetCents => FieldKind::Number {
            min: 0.0,
            max: 100000.0,
            step: 25.0,
            float: false,
        },
        GlobalField::LudicrousMaxTimelines => FieldKind::Number {
            min: 2.0,
            max: 4.0,
            step: 1.0,
            float: false,
        },
        GlobalField::LudicrousMemoryDecayDays => FieldKind::Number {
            min: 1.0,
            max: 3650.0,
            step: 30.0,
            float: false,
        },
        GlobalField::LudicrousGhost => FieldKind::Bool,
        GlobalField::LudicrousSovereigntyLog => FieldKind::Bool,
        GlobalField::LudicrousHealAttempts => FieldKind::Number {
            min: 1.0,
            max: 5.0,
            step: 1.0,
            float: false,
        },
    }
}
