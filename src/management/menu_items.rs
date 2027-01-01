//! Palette menu rows and Backends & Services rows.

use super::*;

impl App {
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
    pub(super) fn toggle_automation(&mut self) -> Result<()> {
        let mut prefs = self.preferences.clone();
        prefs.autofix.enabled = !prefs.autofix.enabled;
        self.save_preferences(prefs)?;
        let note = self.autofix.describe();
        self.toast(format!("Unattended fixes: {note}"), ToastKind::Info);
        self.open_palette(PaletteMode::Backends);
        Ok(())
    }

    pub(super) fn reload_plugins_and_report(&mut self) {
        self.plugins.reload();
        let count = self.plugins.plugins.len();
        self.toast(
            format!("Reloaded {count} plugin(s) and refreshed MCP tools"),
            ToastKind::Success,
        );
    }
}
