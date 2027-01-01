//! Top-level preferences, settings paths, load/save, migration, and workspace paths.
#[allow(unused_imports)]
use super::*;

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
        if let Err(e) = self.intellisense.multiline.validate() {
            bail!("{e}");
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
        prefs.intellisense.multiline.reconcile_preset();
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
            prefs.intellisense.multiline.reconcile_preset();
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
pub(super) fn prepare_legacy_overlay(overlay: &mut Value) {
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
pub(super) fn refresh_builtin_sub_agents(prefs: &mut Preferences) {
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
pub(super) fn canonicalize_providers(prefs: &mut Preferences) {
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
pub(super) fn migrate_removed_backend(agent: &mut AgentConfig, primary: bool, legacy_schema: bool) {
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
pub(super) fn migrate_providers_v5(prefs: &mut Preferences) {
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

pub(super) fn merge(base: &mut Value, overlay: Value) {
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
mod tests {
    use super::super::*;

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
