//! Keyboard/touch-accessible settings, plugin, sub-agent and skill menus.
//! Menus reuse the editor's searchable palette rather than introducing a
//! second navigation/input system.
use crate::app::{App, PaletteMode, ToastKind};
use crate::config::{self, AgentConfig, CommandPolicy, Preferences, SubAgentConfig};
use anyhow::{Result, bail};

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
        from: usize,
        to: usize,
        line: usize,
    },
    JevKey,
    JevUrl,
    EmbeddingModel,
}

#[derive(Clone, Copy)]
enum Field {
    Backend,
    Command,
    Model,
    Endpoint,
    LocalEndpoint,
    ApiKeyEnv,
    Instructions,
    MaxSteps,
    ReadOnly,
    Commands,
    Plugins,
    AllowedPlugins,
    Skills,
    SubAgents,
    MaxDelegations,
    Timeout,
    AutoContext,
    Provider,
    MaxDepth,
    Concurrency,
    StallTimeout,
    GeneratedTools,
    OutputTokens,
    Toolkit,
    ToolkitGroups,
    OnnxProviders,
    OnnxPrecision,
    OnnxThreads,
    OnnxContext,
    OnnxPrefixCache,
    OnnxAdminHacks,
    OnnxSharedMemoryIpc,
    OnnxTemperature,
    OnnxTopP,
    OnnxTopK,
    OnnxMinP,
    OnnxDraftModel,
    EmbeddingPooling,
    RetrievalHybrid,
    RetrievalAgentContext,
}

const FIELDS: &[(Field, &str)] = &[
    (Field::Backend, "Backend"),
    (Field::Command, "Custom ACP command"),
    (Field::Model, "Model"),
    (Field::Endpoint, "API base URL"),
    (Field::LocalEndpoint, "Local ONNX endpoint"),
    (Field::ApiKeyEnv, "API key environment variable"),
    (Field::Instructions, "Instructions"),
    (Field::MaxSteps, "Step budget"),
    (Field::ReadOnly, "Read-only"),
    (Field::Commands, "Command permissions"),
    (Field::Plugins, "AI plugin tools"),
    (Field::AllowedPlugins, "Plugin allowlist"),
    (Field::Skills, "Attached skills"),
    (Field::SubAgents, "Sub-agent delegation"),
    (Field::MaxDelegations, "Delegations per turn"),
    (Field::Timeout, "Task timeout (seconds)"),
    (Field::AutoContext, "Attach editor context"),
    (Field::Provider, "Built-in provider"),
    (Field::MaxDepth, "Maximum agent depth"),
    (Field::Concurrency, "Concurrent tasks"),
    (Field::StallTimeout, "Overwatch stall timeout (seconds)"),
    (Field::GeneratedTools, "Pure generated functions"),
    (Field::OutputTokens, "Model output token budget"),
    (Field::Toolkit, "Extended AI toolkit"),
    (Field::ToolkitGroups, "Toolkit groups"),
    (Field::OnnxProviders, "ONNX execution providers"),
    (Field::OnnxPrecision, "ONNX precision / variant"),
    (Field::OnnxThreads, "ONNX intra-op threads"),
    (Field::OnnxContext, "ONNX context length"),
    (Field::OnnxPrefixCache, "ONNX prefix KV cache"),
    (Field::OnnxAdminHacks, "ONNX admin memory hacks (opt-in)"),
    (Field::OnnxSharedMemoryIpc, "ONNX shared-memory IPC"),
    (Field::OnnxTemperature, "Local temperature"),
    (Field::OnnxTopP, "Local top-p"),
    (Field::OnnxTopK, "Local top-k"),
    (Field::OnnxMinP, "Local min-p"),
    (Field::OnnxDraftModel, "ONNX draft model (speculative)"),
    (Field::EmbeddingPooling, "Embedding pooling"),
    (Field::RetrievalHybrid, "Hybrid retrieval (BM25 + vectors)"),
    (Field::RetrievalAgentContext, "Retrieved context in prompts"),
];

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
        Field::Toolkit => on(a.toolkit).into(),
        Field::ToolkitGroups => a.toolkit_groups.join(", "),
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
            "Empty uses the provider default or discovers a custom server model. Set an exact ID to override."
        }
        Field::Endpoint => {
            "Custom provider only: your own OpenAI-compatible server, e.g. http://127.0.0.1:11434; a bare host gets /v1, other paths are used as written."
        }
        Field::LocalEndpoint => {
            "On-device ONNX server (the default provider). Empty = http://127.0.0.1:8080/v1; loopback servers start automatically when Python has onnxruntime."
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
        Field::Toolkit => {
            "100 workspace, text, buffer, edit, filesystem, search, git, UI, code and session tools; write tools never reach read-only agents"
        }
        Field::ToolkitGroups => {
            "Comma-separated groups (workspace, text, buffers, edit, filesystem, search, git, ui, code, session); empty = all. Narrower groups reduce prompt size"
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
        prefs.editor = config::EditorConfig {
            theme: self.theme.name.clone(),
            minimap: self.settings.minimap,
            whitespace: self.settings.whitespace,
            indent_guides: self.settings.indent_guides,
            line_numbers: self.settings.line_numbers,
            word_wrap: self.settings.word_wrap,
            toolbar: self.settings.toolbar,
        };
        if let Err(e) = self.save_preferences(prefs) {
            self.toast(format!("Settings not saved: {e:#}"), ToastKind::Error);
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
                    ("Color theme", "Choose an editor theme"),
                    (
                        "Backends",
                        "Jev decisions, MCP tools, embeddings and unattended agents",
                    ),
                ] {
                    row(label.into(), description.into());
                }
                for (label, v) in [
                    ("Minimap", on(self.settings.minimap)),
                    ("Render whitespace", on(self.settings.whitespace)),
                    ("Indent guides", on(self.settings.indent_guides)),
                    ("Line numbers", on(self.settings.line_numbers)),
                    ("Word wrap", auto(self.settings.word_wrap)),
                    ("Touch toolbar", auto(self.settings.toolbar)),
                ] {
                    row(
                        format!("{label}: {v}"),
                        "Enter to change; saved for this user across folders".into(),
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
                    String::new(),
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
                for &(field, label) in FIELDS.iter().skip(if sub { 2 } else { 0 }) {
                    let v = value(field, config);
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
                    row(format!("{label}: {display}"), hint(field).into());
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
                row("← Settings".into(), String::new());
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
                row("← Settings".into(), String::new());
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
                row("← Skills".into(), String::new());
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
                row("← Plugins".into(), String::new());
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
                row("← Plugin".into(), String::new());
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
                row("← Settings".into(), String::new());
                for (label, value, hint) in self.backend_rows() {
                    row(format!("{label}: {value}"), hint);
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
    fn backend_rows(&self) -> Vec<(String, String, String)> {
        let mut rows = Vec::new();

        // Jev typed decisions: which backend is actually answering.
        let jev_key = std::env::var("TERMED_JEV_API_KEY")
            .ok()
            .filter(|k| !k.trim().is_empty())
            .is_some();
        let jev_url = std::env::var("TERMED_JEV_URL").unwrap_or_else(|_| "default".into());
        rows.push((
            "Jev decisions".into(),
            if jev_key {
                format!("TypeSafe cloud ({jev_url})")
            } else {
                "local heuristic (offline)".into()
            },
            if jev_key {
                "Enter to replace the API key; Esc keeps it".into()
            } else {
                "Enter to add an API key for calibrated judgments".into()
            },
        ));

        // MCP: how many tools are exposed and whether the bridge is running.
        let tools = crate::mcp::standard_mcp_tools().len();
        rows.push((
            "MCP tools".into(),
            format!(
                "{tools} exposed · bridge {}",
                if self.automation.bridge.is_some() {
                    "connected"
                } else {
                    "idle"
                }
            ),
            "Reload plugins and the tool bridge".into(),
        ));

        // Embeddings: semantic search needs an encoder model.
        let model = if self.preferences.agent.embedding_model.trim().is_empty() {
            crate::embeddings::DEFAULT_EMBEDDING_MODEL.to_string()
        } else {
            self.preferences.agent.embedding_model.clone()
        };
        rows.push((
            "Embeddings".into(),
            model,
            "Enter to change the model, or a directory containing model.onnx".into(),
        ));

        // Unattended agent: off unless the user turns it on.
        rows.push((
            "Unattended fixes".into(),
            self.autofix.describe(),
            "Toggle background analysis; changes always need approval by default".into(),
        ));

        rows
    }

    /// Flip the unattended-analysis switch. Approval stays required: the
    /// toggle only decides whether analysis runs, never whether edits land.
    fn toggle_automation(&mut self) {
        self.autofix.enabled = !self.autofix.enabled;
        let policy = self.autofix.clone();
        let note = policy.describe();
        self.toast(format!("Unattended fixes: {note}"), ToastKind::Info);
    }

    fn reload_plugins_and_report(&mut self) {
        self.plugins.reload();
        let count = self.plugins.plugins.len();
        self.toast(
            format!("Reloaded {count} plugin(s) and refreshed MCP tools"),
            ToastKind::Success,
        );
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

    fn select_field(&mut self, field: Field, label: &str, sub: bool) -> Result<()> {
        let id = self.management.sub_agent.clone().unwrap_or_default();
        // Toggle fields mutate and save immediately; the rest only open a
        // text editor, so they read the live config and never pay for a
        // full Preferences clone.
        let toggle = matches!(
            field,
            Field::ReadOnly
                | Field::Plugins
                | Field::SubAgents
                | Field::GeneratedTools
                | Field::Toolkit
                | Field::AutoContext
                | Field::Commands
                | Field::OnnxPrefixCache
                | Field::OnnxAdminHacks
                | Field::OnnxSharedMemoryIpc
                | Field::RetrievalHybrid
                | Field::RetrievalAgentContext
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
            match field {
                Field::ReadOnly => config.read_only = !config.read_only,
                Field::Plugins => config.plugins = !config.plugins,
                Field::SubAgents => config.sub_agents = !config.sub_agents,
                Field::GeneratedTools => config.generated_tools = !config.generated_tools,
                Field::Toolkit => config.toolkit = !config.toolkit,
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
                hint(field),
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
            Some(EditTarget::JevKey)
            | Some(EditTarget::JevUrl)
            | Some(EditTarget::EmbeddingModel) => Some(PaletteMode::Backends),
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
        if mode == PaletteMode::Input {
            if let Some(edit) = &mut self.management.edit {
                edit.value = input.clone();
            }
        }
        let result = self.management_action(mode, index, input);
        if let Err(e) = result {
            self.toast(format!("{e:#}"), ToastKind::Error);
            self.open_palette(mode);
        }
        if let (Some(index), Some(p)) = (index, self.palette.as_mut()) {
            if p.mode == mode && mode != PaletteMode::Input {
                if let Some(selected) = p.filtered.iter().position(|item| item.index == index) {
                    p.selected = selected;
                }
            }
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
                0 => self.open_palette(PaletteMode::AgentSettings), 1 => self.open_palette(PaletteMode::SubAgents),
                2 => self.open_palette(PaletteMode::Skills), 3 => self.open_palette(PaletteMode::Plugins), 4 => self.open_palette(PaletteMode::Themes),
                5 => self.open_palette(PaletteMode::Backends),
                6..=11 => {
                    let mut prefs = self.preferences.clone();
                    match i { 6=>prefs.editor.minimap=!prefs.editor.minimap, 7=>prefs.editor.whitespace=!prefs.editor.whitespace,
                        8=>prefs.editor.indent_guides=!prefs.editor.indent_guides, 9=>prefs.editor.line_numbers=!prefs.editor.line_numbers,
                        10=>prefs.editor.word_wrap=cycle(prefs.editor.word_wrap), _=>prefs.editor.toolbar=cycle(prefs.editor.toolbar) }
                    self.save_preferences(prefs)?; self.open_palette(mode);
                }
                12 => { let path = config::user_settings_path(); if !path.exists() { self.save_preferences(self.preferences.clone())?; } self.open_file(&path); }
                13 => { self.reload_preferences(); self.open_palette(mode); }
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
                    if let Some(&(field,label)) = FIELDS.get(field_index) { self.select_field(field,label,sub)?; }
                    else if sub { self.open_palette(PaletteMode::ConfirmRemoveSubAgent); }
                    else { match field_index - FIELDS.len() {
                        0 => {
                            let mut prefs=self.preferences.clone();
                            prefs.agent.use_local();
                            self.save_preferences(prefs)?;
                            self.toast("Local ONNX inference selected; the server starts on the first prompt",ToastKind::Success);
                            self.open_palette(mode);
                        }
                        1 => {
                            let summary=serde_json::to_string_pretty(&self.automation.overwatch.snapshot(None))?;
                            self.agent.entries.push(crate::agent::Entry::Notice{text:format!("Agent overwatch\n{summary}"),error:false});
                            self.palette=None;self.show_agent=true;self.focus=crate::app::Focus::Agent;
                        }
                        2 => {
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
            PaletteMode::Backends => match i {
                0 => self.open_palette(PaletteMode::Settings),
                1 => self.toggle_automation(),
                2 => self.edit_value(
                    EditTarget::JevKey,
                    "Jev API key",
                    "Stored privately; decides permissions with calibrated confidence",
                    String::new(),
                ),
                3 => self.edit_value(
                    EditTarget::JevUrl,
                    "Jev endpoint",
                    "Example: https://api.typesafe.ai/v1",
                    std::env::var("TERMED_JEV_URL").unwrap_or_default(),
                ),
                4 => self.edit_value(
                    EditTarget::EmbeddingModel,
                    "Embedding model",
                    "Hugging Face repo id or local directory; used for semantic search",
                    self.preferences.agent.embedding_model.clone(),
                ),
                5 => self.reload_plugins_and_report(),
                _ => {}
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
        let input = input.trim();
        let return_mode = match edit.target {
            EditTarget::JevKey => {
                // Environment-only: the key never enters the settings file.
                self.management.edit = None;
                if input.is_empty() {
                    self.toast(
                        "No key entered; Jev stays on the local heuristic",
                        ToastKind::Info,
                    );
                } else {
                    self.toast(
                        "Set TERMED_JEV_API_KEY in your shell (the key is not written to settings)",
                        ToastKind::Info,
                    );
                }
                self.open_palette(PaletteMode::Backends);
                return Ok(());
            }
            EditTarget::JevUrl => {
                self.management.edit = None;
                self.toast(
                    if input.is_empty() {
                        "Set TERMED_JEV_URL in your shell to use a non-default endpoint".to_string()
                    } else {
                        format!("Set TERMED_JEV_URL={input} in your shell to use it")
                    },
                    ToastKind::Info,
                );
                self.open_palette(PaletteMode::Backends);
                return Ok(());
            }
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
                        set_field(&mut prefs.agent, field, input)?;
                        PaletteMode::AgentSettings
                    }
                    EditTarget::Sub(id, field) => {
                        let profile = prefs
                            .sub_agents
                            .iter_mut()
                            .find(|p| p.id == id)
                            .ok_or_else(|| anyhow::anyhow!("Profile not found"))?;
                        set_field(&mut profile.agent, field, input)?;
                        PaletteMode::SubAgentSettings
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

fn set_field(a: &mut AgentConfig, field: Field, input: &str) -> Result<()> {
    match field {
        Field::Backend => a.backend = input.into(),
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
        Field::Model => a.model = input.into(),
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
        Field::OnnxDraftModel => a.onnx.draft_model = input.into(),
        Field::EmbeddingPooling => a.onnx.embedding_pooling = input.trim().to_ascii_lowercase(),
        Field::ToolkitGroups => {
            for group in csv(input) {
                if !crate::toolkit::group_ids().contains(&group.as_str()) {
                    anyhow::bail!(
                        "Unknown toolkit group \"{group}\"; choose from {}",
                        crate::toolkit::group_ids().join(", ")
                    );
                }
            }
            a.toolkit_groups = csv(input);
        }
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
        _ => bail!("This setting is a toggle"),
    }
    Ok(())
}
