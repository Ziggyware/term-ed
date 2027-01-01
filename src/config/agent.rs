//! Command policy, agent/provider configuration, and sub-agent profiles.
#[allow(unused_imports)]
use super::*;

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
    pub(super) fn normalize_for_provider(&mut self, provider: &str) {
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


#[cfg(test)]
mod tests {
    use super::super::*;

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
}
