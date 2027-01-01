//! AI panels: policy settings, MCP hub and A2A peers/contracts.

use super::*;

impl DesktopApp {
    /// Persist one AI-policy mutation through the same validated
    /// save path as the settings palette; failures toast, never
    /// pretend to have saved.
    fn save_ai(&mut self, mutate: impl FnOnce(&mut crate::config::AiConfig)) {
        let mut prefs = self.app.preferences.clone();
        mutate(&mut prefs.agent.ai);
        if let Err(e) = self.app.save_preferences(prefs) {
            self.app
                .toast(format!("AI settings: {e:#}"), crate::app::ToastKind::Error);
        }
    }

    /// AI settings panel: presets first, raw knobs under them, all
    /// painted from the snapshot row model; a click cycles the value
    /// and persists it.
    pub(super) fn ai_panel(&mut self, ui: &mut egui::Ui, view: &SessionView, pal: &Palette) {
        ui.label(
            egui::RichText::new("AI SETTINGS")
                .color(col(pal.sidebar_dim))
                .size(11.0)
                .strong(),
        );
        ui.label(
            egui::RichText::new(&view.ai_settings.summary)
                .color(col(pal.accent))
                .size(11.5),
        );
        ui.horizontal_wrapped(|ui| {
            if chip(ui, pal, "Agent config", false)
                .on_hover_text("Full agent configuration palette")
                .clicked()
            {
                self.app.run(Command::AgentSettings);
            }
            if chip(ui, pal, "MCP", false).clicked() {
                self.activity = Activity::Mcp;
            }
            if chip(ui, pal, "A2A", false).clicked() {
                self.activity = Activity::A2a;
            }
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("ai-settings")
            .show(ui, |ui| {
                let mut group = "";
                for row in &view.ai_settings.rows {
                    if row.group != group {
                        group = row.group;
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(group.to_uppercase())
                                .color(col(pal.sidebar_dim))
                                .size(11.0)
                                .strong(),
                        );
                    }
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(&row.label)
                                .color(col(pal.sidebar_fg))
                                .size(12.0),
                        );
                        if chip(ui, pal, &row.value, false)
                            .on_hover_text(row.hint)
                            .clicked()
                        {
                            let id = row.id;
                            self.save_ai(|ai| {
                                ai.cycle(id);
                            });
                        }
                    });
                }
            });
    }

    /// MCP panel: servers with health/latency, persisted enable +
    /// authority ceiling + sampling budget, per-tool enable and a
    /// test-call entry, then the recent trace log.
    pub(super) fn mcp_panel(&mut self, ui: &mut egui::Ui, view: &SessionView, pal: &Palette) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("MCP SERVERS")
                    .color(col(pal.sidebar_dim))
                    .size(11.0)
                    .strong(),
            );
            if chip(ui, pal, "Hub", false)
                .on_hover_text("MCP hub list (refreshes discovery)")
                .clicked()
            {
                self.app.run(Command::McpHubPanel);
            }
            if chip(ui, pal, "Prompts", false).clicked() {
                self.app.run(Command::McpPrompts);
            }
            if chip(ui, pal, "Resources", false).clicked() {
                self.app.run(Command::McpResources);
            }
        });
        ui.label(
            egui::RichText::new(&view.mcp.health)
                .color(col(pal.accent))
                .size(11.5),
        );
        ui.label(
            egui::RichText::new(&view.mcp.sampling_line)
                .color(col(pal.sidebar_dim))
                .size(11.5),
        );
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("mcp-servers")
            .max_height(420.0)
            .show(ui, |ui| {
                if view.mcp.servers.is_empty() {
                    ui.label(
                        egui::RichText::new(
                            "No MCP servers discovered (.mcp.json / Cursor / VS Code / Zed / Claude configs).",
                        )
                        .color(col(pal.sidebar_dim))
                        .size(12.0),
                    );
                }
                for server in &view.mcp.servers {
                    let dot = if !server.enabled {
                        "○"
                    } else if server.connected {
                        "●"
                    } else {
                        "◐"
                    };
                    ui.horizontal_wrapped(|ui| {
                        if chip(ui, pal, &format!("{dot} {}", server.name), server.enabled)
                            .on_hover_text("Enable / disable server (persisted)")
                            .clicked()
                        {
                            let name = server.name.clone();
                            self.save_ai(|ai| {
                                ai.mcp.toggle_server(&name);
                            });
                        }
                        ui.label(
                            egui::RichText::new(&server.status)
                                .color(col(if server.connected {
                                    pal.success
                                } else {
                                    pal.sidebar_dim
                                }))
                                .size(11.5),
                        );
                    });
                    ui.label(
                        egui::RichText::new(format!(
                            "{} · {} tools · {} resources · {} prompts{}",
                            server.transport,
                            server.tools.len(),
                            server.resource_count,
                            server.prompt_count,
                            if server.env_keys.is_empty() {
                                String::new()
                            } else {
                                format!(" · env: {}", server.env_keys.join(", "))
                            },
                        ))
                        .color(col(pal.sidebar_dim))
                        .size(11.0),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if chip(
                            ui,
                            pal,
                            &format!("ceiling: {}", server.authority_ceiling),
                            false,
                        )
                        .on_hover_text("Authority ceiling for this server's tools")
                        .clicked()
                        {
                            let name = server.name.clone();
                            self.save_ai(|ai| {
                                ai.mcp.cycle_ceiling(&name);
                            });
                        }
                        if chip(
                            ui,
                            pal,
                            &format!(
                                "sampling: {} left of {}",
                                server.sampling_remaining, server.sampling_budget
                            ),
                            false,
                        )
                        .on_hover_text("Per-server sampling budget override")
                        .clicked()
                        {
                            let name = server.name.clone();
                            self.save_ai(|ai| {
                                ai.mcp.cycle_sampling_budget(&name);
                            });
                        }
                    });
                    for tool in &server.tools {
                        ui.horizontal_wrapped(|ui| {
                            ui.add_space(14.0);
                            if chip(
                                ui,
                                pal,
                                &format!(
                                    "{} {}",
                                    if tool.enabled { "●" } else { "○" },
                                    tool.name
                                ),
                                tool.enabled,
                            )
                            .on_hover_text(if tool.description.is_empty() {
                                "Enable / disable tool (persisted)"
                            } else {
                                &tool.description
                            })
                            .clicked()
                            {
                                let (srv, name) = (server.name.clone(), tool.name.clone());
                                self.save_ai(|ai| {
                                    ai.mcp.toggle_tool(&srv, &name);
                                });
                            }
                            if chip(ui, pal, "test", false)
                                .on_hover_text("Stage a permission-gated test call in the agent input")
                                .clicked()
                            {
                                self.mcp_test_call(&tool.namespaced, &tool.required_args);
                            }
                        });
                    }
                    ui.add_space(6.0);
                }
            });
        ui.separator();
        ui.label(
            egui::RichText::new("TRACE")
                .color(col(pal.sidebar_dim))
                .size(11.0)
                .strong(),
        );
        egui::ScrollArea::vertical()
            .id_salt("mcp-trace")
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if view.mcp.trace_lines.is_empty() {
                    ui.label(
                        egui::RichText::new("No trace events yet.")
                            .color(col(pal.sidebar_dim))
                            .size(11.5),
                    );
                }
                for line in &view.mcp.trace_lines {
                    ui.label(
                        egui::RichText::new(line)
                            .color(col(pal.sidebar_fg))
                            .size(11.0)
                            .monospace(),
                    );
                }
                for line in &view.mcp.slowest_tools {
                    ui.label(
                        egui::RichText::new(format!("slow: {line}"))
                            .color(col(pal.warning))
                            .size(11.0)
                            .monospace(),
                    );
                }
            });
    }

    /// Validate a test call against the hub inventory, then stage it
    /// in the agent input so it runs through the normal
    /// permission-gated tool path — never executed from the panel.
    fn mcp_test_call(&mut self, namespaced: &str, required_args: &[String]) {
        match self.app.mcp_hub_view.build_test_call(namespaced, "{}") {
            Ok(plan) => {
                self.app.agent.input = format!(
                    "Call the MCP tool {} with arguments {} and report the result.",
                    plan.namespaced, plan.args_json
                );
                self.app.agent.cursor = self.app.agent.input.chars().count();
                self.app.show_agent = true;
                self.app.focus = Focus::Agent;
            }
            Err(e) => {
                let hint = if required_args.is_empty() {
                    e
                } else {
                    format!("{e} (required: {})", required_args.join(", "))
                };
                self.app.toast(hint, crate::app::ToastKind::Info);
                self.app.agent.input = format!("Call the MCP tool {namespaced} with arguments: ");
                self.app.agent.cursor = self.app.agent.input.chars().count();
                self.app.show_agent = true;
                self.app.focus = Focus::Agent;
            }
        }
    }

    /// A2A panel: configured peers (agent-card info, enable,
    /// ceiling), roster/task states, contracts, contract defaults.
    pub(super) fn a2a_panel(&mut self, ui: &mut egui::Ui, view: &SessionView, pal: &Palette) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("A2A AGENTS")
                    .color(col(pal.sidebar_dim))
                    .size(11.0)
                    .strong(),
            );
            if chip(ui, pal, "Roster", false).clicked() {
                self.app.run(Command::AgentRoster);
            }
            if chip(ui, pal, "Contracts", false).clicked() {
                self.app.run(Command::AgentContracts);
            }
        });
        ui.label(
            egui::RichText::new(format!("defaults: {}", view.a2a.contract_defaults_line))
                .color(col(pal.sidebar_dim))
                .size(11.5),
        );
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("a2a-panel")
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(format!("PEERS ({})", view.a2a.peers.len()))
                        .color(col(pal.sidebar_dim))
                        .size(11.0)
                        .strong(),
                );
                if view.a2a.peers.is_empty() {
                    ui.label(
                        egui::RichText::new(
                            "No A2A peers configured. Add peers under agent.ai.a2a.peers in settings.",
                        )
                        .color(col(pal.sidebar_dim))
                        .size(12.0),
                    );
                }
                for peer in &view.a2a.peers {
                    ui.horizontal_wrapped(|ui| {
                        if chip(
                            ui,
                            pal,
                            &format!(
                                "{} {}",
                                if peer.enabled { "●" } else { "○" },
                                if peer.name.is_empty() { &peer.id } else { &peer.name }
                            ),
                            peer.enabled,
                        )
                        .on_hover_text("Enable / disable peer (persisted)")
                        .clicked()
                        {
                            let id = peer.id.clone();
                            self.save_ai(|ai| {
                                ai.a2a.toggle_peer(&id);
                            });
                        }
                        if chip(ui, pal, &format!("ceiling: {}", peer.authority_ceiling), false)
                            .clicked()
                        {
                            let id = peer.id.clone();
                            self.save_ai(|ai| {
                                ai.a2a.cycle_peer_ceiling(&id);
                            });
                        }
                    });
                    ui.label(
                        egui::RichText::new(format!(
                            "{}{}",
                            peer.endpoint,
                            if peer.skills.is_empty() {
                                String::new()
                            } else {
                                format!(" · skills: {}", peer.skills.join(", "))
                            },
                        ))
                        .color(col(pal.sidebar_dim))
                        .size(11.0),
                    );
                }
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(format!("TASKS ({})", view.a2a.agents.len()))
                        .color(col(pal.sidebar_dim))
                        .size(11.0)
                        .strong(),
                );
                if view.a2a.agents.is_empty() {
                    ui.label(
                        egui::RichText::new("No agents in the roster yet.")
                            .color(col(pal.sidebar_dim))
                            .size(12.0),
                    );
                }
                for agent in &view.a2a.agents {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} {} · {} · {}{}",
                            if agent.active { "●" } else { "○" },
                            agent.name,
                            agent.role,
                            agent.status,
                            agent
                                .parent
                                .as_ref()
                                .map(|p| format!(" · under {p}"))
                                .unwrap_or_default(),
                        ))
                        .color(col(if agent.over_budget {
                            pal.error
                        } else {
                            pal.sidebar_fg
                        }))
                        .size(12.0),
                    );
                    ui.label(
                        egui::RichText::new(format!(
                            "  {} {}",
                            agent.budget_bar, agent.budget_line
                        ))
                        .color(col(pal.sidebar_dim))
                        .size(11.0)
                        .monospace(),
                    );
                }
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(format!("CONTRACTS ({})", view.a2a.contracts.len()))
                        .color(col(pal.sidebar_dim))
                        .size(11.0)
                        .strong(),
                );
                if view.a2a.contracts.is_empty() {
                    ui.label(
                        egui::RichText::new("No contracts yet.")
                            .color(col(pal.sidebar_dim))
                            .size(12.0),
                    );
                }
                for contract in &view.a2a.contracts {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} · {} · {}",
                            contract.title, contract.agent_id, contract.state
                        ))
                        .color(col(if contract.terminal {
                            pal.sidebar_dim
                        } else {
                            pal.accent
                        }))
                        .size(12.0),
                    );
                    ui.label(
                        egui::RichText::new(format!("  {}", contract.budget_line))
                            .color(col(pal.sidebar_dim))
                            .size(11.0),
                    );
                    for criterion in &contract.criteria {
                        ui.label(
                            egui::RichText::new(format!("  · {criterion}"))
                                .color(col(pal.sidebar_dim))
                                .size(11.0),
                        );
                    }
                }
            });
    }
}
