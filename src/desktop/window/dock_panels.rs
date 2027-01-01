//! Docked panels: agent chat and terminal.

use super::*;

impl DesktopApp {
    pub(super) fn agent_panel(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        ui.horizontal(|ui| {
            wrap_label(ui,
                egui::RichText::new("AI AGENT")
                    .color(col(pal.sidebar_dim))
                    .size(11.0)
                    .strong(),
            );
            if chip(ui, &pal, "New", false).clicked() {
                self.app.run(Command::AgentNewChat);
            }
            if view.agent.working && chip(ui, &pal, "Stop", false).clicked() {
                self.app.run(Command::AgentStop);
            }
            if chip(ui, &pal, "Model", false).clicked() {
                self.app.run(Command::AgentModel);
            }
            if chip(ui, &pal, "⚙", false)
                .on_hover_text("Agent settings")
                .clicked()
            {
                self.app.run(Command::AgentSettings);
            }
            if chip(ui, &pal, "⤢", view.agent.expanded)
                .on_hover_text("Expand / dock")
                .clicked()
            {
                self.app.agent_expanded = !self.app.agent_expanded;
            }
            if chip(ui, &pal, "✕", false).clicked() {
                self.app.run(Command::AgentToggle);
            }
        });
        let mut meta = view.agent.state_label.clone();
        meta.push_str(&format!(
            " · {} lines · MCP {}/{} · A2A {} active",
            view.agent.lines.len(),
            view.status.mcp_connected,
            view.status.mcp_total,
            view.status.a2a_active
        ));
        if let Some(model) = &view.agent.model_label {
            meta.push_str(&format!(" · {model}"));
        }
        if let Some(context) = &view.agent.context_label {
            meta.push_str(&format!(" · {context}"));
        }
        wrap_label(ui,
            egui::RichText::new(meta)
                .color(col(pal.sidebar_dim))
                .size(12.0),
        );
        if view.agent.working {
            let turn = view.agent.turn_secs.unwrap_or(0);
            let idle = view.agent.idle_secs;
            wrap_label(ui,
                egui::RichText::new(format!(
                    "Working {turn}s · last activity {idle}s ago{}",
                    if idle >= 20 {
                        " — waiting on the model/provider"
                    } else {
                        ""
                    }
                ))
                .color(if idle >= 60 {
                    col(pal.warning)
                } else {
                    col(pal.accent)
                })
                .size(12.0),
            );
        }
        ui.separator();
        let mut answer: Option<(usize, String)> = None;
        egui::ScrollArea::vertical()
            .stick_to_bottom(view.agent.working)
            .max_height((ui.available_height() - 110.0).max(80.0))
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width());
                if view.agent.lines.is_empty() {
                    wrap_label(ui,
                        egui::RichText::new(
                            "Ask the agent to edit, explain or build. Enter sends; permission prompts appear here as buttons.",
                        )
                        .color(col(pal.sidebar_dim)),
                    );
                }
                // UE-330: paint by kind — diffs, code, tool cards and
                // headings keep their shape instead of flattening to
                // tag + plain label. Depth indents nested tool work.
                for (line_idx, line) in view.agent.lines.iter().enumerate() {
                    let indent = (line.depth.min(8) as f32) * 14.0;
                    ui.spacing_mut().indent = indent;
                    ui.indent(("agent-line", line_idx), |ui| {
                        let text = &line.text;
                        let tag_label = |ui: &mut egui::Ui, tag: &str, color: Color32| {
                            wrap_label(ui,
                                egui::RichText::new(tag).color(color).size(11.0).strong(),
                            );
                        };
                        match line.kind {
                            "heading" => {
                                ui.add_space(4.0);
                                if !text.is_empty() {
                                    wrap_label(ui,
                                        egui::RichText::new(text)
                                            .color(col(pal.accent))
                                            .size(14.0)
                                            .strong(),
                                    );
                                }
                                ui.separator();
                            }
                            "diff-add" | "diff-del" => {
                                let added = line.kind == "diff-add";
                                let color = if added {
                                    col(pal.diff_added)
                                } else {
                                    col(pal.diff_deleted)
                                };
                                let resp = egui::Frame::new()
                                    .fill(tint(color, 36))
                                    .inner_margin(egui::Margin::symmetric(8, 3))
                                    .show(ui, |ui| {
                                        ui.set_max_width(ui.available_width());
                                        wrap_label(ui,
                                            egui::RichText::new(text)
                                                .color(col(pal.fg))
                                                .font(FontId::monospace(12.5)),
                                        );
                                    });
                                // Solid edge in the diff colour.
                                let r = resp.response.rect;
                                ui.painter().rect_filled(
                                    Rect::from_min_size(r.min, Vec2::new(3.0, r.height())),
                                    0.0,
                                    color,
                                );
                            }
                            "code" => {
                                egui::Frame::new()
                                    .fill(col(pal.input_bg))
                                    .stroke(Stroke::new(1.0_f32, col(pal.border)))
                                    .corner_radius(4.0)
                                    .inner_margin(egui::Margin::symmetric(8, 5))
                                    .show(ui, |ui| {
                                        ui.set_max_width(ui.available_width());
                                        wrap_label(ui,
                                            egui::RichText::new(text)
                                                .color(col(pal.fg))
                                                .font(FontId::monospace(12.5)),
                                        );
                                    });
                            }
                            "tool" | "tool-error" => {
                                let failed = line.kind == "tool-error";
                                let edge = if failed {
                                    col(pal.error)
                                } else {
                                    col(pal.accent)
                                };
                                let resp = egui::Frame::new()
                                    .fill(col(pal.popup_bg))
                                    .stroke(Stroke::new(1.0_f32, col(pal.border)))
                                    .corner_radius(4.0)
                                    .inner_margin(egui::Margin::symmetric(8, 5))
                                    .show(ui, |ui| {
                                        ui.set_max_width(ui.available_width());
                                        tag_label(
                                            ui,
                                            if failed { "Tool error" } else { "Tool" },
                                            if failed {
                                                col(pal.error)
                                            } else {
                                                col(pal.sidebar_dim)
                                            },
                                        );
                                        if !text.is_empty() {
                                            wrap_label(ui,
                                                egui::RichText::new(text)
                                                    .color(if failed {
                                                        col(pal.error)
                                                    } else {
                                                        col(pal.fg)
                                                    })
                                                    .font(FontId::monospace(12.0)),
                                            );
                                        }
                                    });
                                // Left border marks the card as tool work.
                                let r = resp.response.rect;
                                ui.painter().rect_filled(
                                    Rect::from_min_size(r.min, Vec2::new(3.0, r.height())),
                                    0.0,
                                    edge,
                                );
                            }
                            "error" => {
                                let resp = egui::Frame::new()
                                    .fill(tint(col(pal.error), 32))
                                    .inner_margin(egui::Margin::symmetric(8, 5))
                                    .show(ui, |ui| {
                                        ui.set_max_width(ui.available_width());
                                        tag_label(ui, "Error", col(pal.error));
                                        if !text.is_empty() {
                                            wrap_label(ui,
                                                egui::RichText::new(text)
                                                    .color(col(pal.error))
                                                    .size(13.0),
                                            );
                                        }
                                    });
                                let r = resp.response.rect;
                                ui.painter().rect_filled(
                                    Rect::from_min_size(r.min, Vec2::new(3.0, r.height())),
                                    0.0,
                                    col(pal.error),
                                );
                            }
                            "permission" => {
                                egui::Frame::new()
                                    .fill(tint(col(pal.accent), 28))
                                    .stroke(Stroke::new(1.0_f32, col(pal.accent)))
                                    .corner_radius(4.0)
                                    .inner_margin(egui::Margin::symmetric(8, 5))
                                    .show(ui, |ui| {
                                        ui.set_max_width(ui.available_width());
                                        tag_label(ui, "Permission needed", col(pal.accent));
                                        if !text.is_empty() {
                                            wrap_label(ui,
                                                egui::RichText::new(text)
                                                    .color(col(pal.fg))
                                                    .size(13.0),
                                            );
                                        }
                                    });
                            }
                            "user" => {
                                egui::Frame::new()
                                    .fill(tint(col(pal.sidebar_selected), 160))
                                    .corner_radius(4.0)
                                    .inner_margin(egui::Margin::symmetric(8, 5))
                                    .show(ui, |ui| {
                                        ui.set_max_width(ui.available_width());
                                        tag_label(ui, "You", col(pal.accent));
                                        if !text.is_empty() {
                                            wrap_label(ui,
                                                egui::RichText::new(text)
                                                    .color(col(pal.fg))
                                                    .size(13.0),
                                            );
                                        }
                                    });
                            }
                            "thought" | "notice" => {
                                if !text.is_empty() {
                                    wrap_label(ui,
                                        egui::RichText::new(text)
                                            .color(col(pal.sidebar_dim))
                                            .size(12.5)
                                            .italics(),
                                    );
                                }
                            }
                            // assistant / agent / plan / anything new:
                            // prose, plan keeps its accent tag.
                            other => {
                                if other == "plan" {
                                    tag_label(ui, "Plan", col(pal.accent));
                                }
                                if !text.is_empty() {
                                    wrap_label(ui,
                                        egui::RichText::new(text)
                                            .color(col(pal.fg))
                                            .size(13.0),
                                    );
                                }
                            }
                        }
                        if !line.options.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                for (idx, (id, label, chosen)) in
                                    line.options.iter().enumerate()
                                {
                                    let text = format!("{}. {label}", idx + 1);
                                    if chip(ui, &pal, &text, *chosen).clicked() && !chosen {
                                        answer = Some((line.entry, id.clone()));
                                    }
                                }
                            });
                        }
                    });
                    ui.add_space(6.0);
                }
                ui.spacing_mut().indent = 18.0;
            });
        if let Some((entry, option)) = answer {
            self.app.agent_answer_permission(entry, Some(&option));
        }
        ui.separator();
        let input_text = if view.agent.input.is_empty() {
            "Message the agent… (Enter sends)".to_owned()
        } else {
            let chars: Vec<char> = view.agent.input.chars().collect();
            let cursor = view.agent.input_cursor.min(chars.len());
            let before: String = chars[..cursor].iter().collect();
            let after: String = chars[cursor..].iter().collect();
            format!("{before}▏{after}")
        };
        let focused = view.focus == Focus::Agent;
        // Wrapped input: long messages wrap to panel width and the
        // row grows with the wrapped line count (capped), instead of
        // clipping at the panel edge.
        let input_wrap_w = (ui.available_width() - 16.0).max(40.0);
        let input_galley = ui.painter().layout(
            input_text.clone(),
            FontId::proportional(13.0),
            if view.agent.input.is_empty() {
                col(pal.sidebar_dim)
            } else {
                col(pal.fg)
            },
            input_wrap_w,
        );
        let input_h = (input_galley.size().y + 14.0).clamp(30.0, 120.0);
        let resp = row(
            ui,
            &pal,
            focused,
            false,
            focused,
            false,
            input_h,
            |painter, rect| {
                painter.galley(
                    Pos2::new(rect.left() + 8.0, rect.top() + 7.0),
                    input_galley.clone(),
                    col(pal.fg),
                );
            },
        );
        if resp.clicked() {
            self.app.focus = Focus::Agent;
        }
        ui.horizontal(|ui| {
            if chip(ui, &pal, "Send", true).clicked() {
                self.app.focus = Focus::Agent;
                self.app.agent_send();
            }
            if chip(ui, &pal, "Pick agent", false).clicked() {
                self.app.run(Command::AgentPick);
            }
            if chip(ui, &pal, "Diagnostics", false).clicked() {
                self.app.run(Command::AgentDiagnostics);
            }
        });
    }

    pub(super) fn terminal_panel(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("TERMINAL")
                    .color(col(pal.sidebar_dim))
                    .size(11.0)
                    .strong(),
            );
            for term in &view.terminals {
                if chip(ui, &pal, &term.title, term.focused).clicked() {
                    for t in &mut self.app.terminals {
                        t.focused = t.id == term.id;
                    }
                    self.app.terminal_focused = true;
                    self.app.focus = Focus::Terminal;
                }
            }
            if chip(ui, &pal, "+", false)
                .on_hover_text("New terminal")
                .clicked()
            {
                self.app.run(Command::NewTerminal);
            }
            if chip(ui, &pal, "✕", false)
                .on_hover_text("Close terminal")
                .clicked()
            {
                self.app.run(Command::CloseTerminal);
            }
        });
        if let Some(term) = view
            .terminals
            .iter()
            .find(|t| t.focused)
            .or_else(|| view.terminals.first())
        {
            egui::ScrollArea::vertical()
                .stick_to_bottom(true)
                .max_height((ui.available_height() - 34.0).max(40.0))
                .show(ui, |ui| {
                    for line in &term.lines {
                        ui.label(
                            egui::RichText::new(line)
                                .color(col(pal.fg))
                                .font(FontId::monospace(12.5)),
                        );
                    }
                });
            let prompt = format!("> {}▏", term.input);
            let focused = view.focus == Focus::Terminal;
            let resp = row(
                ui,
                &pal,
                focused,
                false,
                focused,
                false,
                26.0,
                |painter, rect| {
                    painter.text(
                        Pos2::new(rect.left() + 8.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        &prompt,
                        FontId::monospace(12.5),
                        col(pal.fg),
                    );
                },
            );
            if resp.clicked() {
                self.app.focus = Focus::Terminal;
                self.app.terminal_focused = true;
            }
        }
    }
}
