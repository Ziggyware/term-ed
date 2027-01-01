//! Window chrome: menu bar, status bar and side-panel dispatch.

use super::*;

impl DesktopApp {
    pub(super) fn menu_bar(&mut self, ctx: &egui::Context, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        egui::TopBottomPanel::top("menu")
            .frame(egui::Frame::new().fill(col(pal.titlebar_bg)))
            .show(ctx, |ui| {
                egui::ScrollArea::horizontal().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("term-ed · {}", view.root_name))
                                .color(col(pal.accent))
                                .strong(),
                        );
                        ui.separator();
                        for (label, cmd, hint) in [
                            ("New", Command::NewFile, "Ctrl+N"),
                            ("Open…", Command::QuickOpen, "Ctrl+P"),
                            ("Save", Command::Save, "Ctrl+S"),
                            ("Save All", Command::SaveAll, "Ctrl+K S"),
                            ("Find", Command::Find, "Ctrl+F"),
                            ("Search Files", Command::FindInFiles, "Ctrl+Shift+I"),
                            ("Terminal", Command::NewTerminal, "Ctrl+Shift+`"),
                            ("Palette", Command::CommandPalette, "Ctrl+Shift+P"),
                            ("Theme", Command::SelectTheme, ""),
                            ("Settings", Command::Settings, "Ctrl+,"),
                            ("Agent", Command::AgentToggle, "Ctrl+K A"),
                            (
                                "✦ AI",
                                Command::OpenAiMenu,
                                "Invented actions for this context",
                            ),
                        ] {
                            let selected = (cmd == Command::AgentToggle && view.agent.visible)
                                || (cmd == Command::FindInFiles && view.search.visible);
                            if chip(ui, &pal, label, selected)
                                .on_hover_text(hint)
                                .clicked()
                            {
                                self.app.run(cmd);
                            }
                        }
                    });
                });
            });
    }

    pub(super) fn status_bar(&mut self, ctx: &egui::Context, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        let s = &view.status;
        egui::TopBottomPanel::bottom("status")
            .frame(egui::Frame::new().fill(col(pal.status_bg)))
            .show(ctx, |ui| {
                egui::ScrollArea::horizontal().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if let Some(branch) = &s.branch {
                            ui.label(
                                egui::RichText::new(format!("⎇ {branch}"))
                                    .color(col(pal.status_fg))
                                    .size(12.0),
                            );
                            ui.separator();
                        }
                        // Information-density segments: every value is
                        // real computed state from the session snapshot.
                        let seg = |ui: &mut egui::Ui, text: String| {
                            ui.label(
                                egui::RichText::new(text)
                                    .color(col(pal.status_fg))
                                    .size(12.0),
                            );
                        };
                        if s.git_changed > 0 {
                            seg(ui, format!("± {} changed", s.git_changed));
                        }
                        if s.tab_count > 0 {
                            seg(
                                ui,
                                format!("▤ {} tabs · {} dirty", s.tab_count, s.dirty_tabs),
                            );
                        }
                        if s.mcp_total > 0 {
                            seg(ui, format!("MCP {}/{}", s.mcp_connected, s.mcp_total));
                        }
                        if s.a2a_active > 0 || s.contracts_open > 0 {
                            seg(
                                ui,
                                format!(
                                    "A2A {} active · {} contracts",
                                    s.a2a_active, s.contracts_open
                                ),
                            );
                        }
                        if s.tests_passed + s.tests_failed > 0 {
                            seg(
                                ui,
                                format!("✓ {} ✕ {} tests", s.tests_passed, s.tests_failed),
                            );
                        }
                        if s.selection_lines > 1 {
                            seg(ui, format!("sel {} lines", s.selection_lines));
                        }
                        if s.find_matches > 0 {
                            seg(ui, format!("⌕ {} matches", s.find_matches));
                        }
                        if chip(
                            ui,
                            &pal,
                            &format!("✕ {}  ⚠ {}", s.errors, s.warnings),
                            false,
                        )
                        .on_hover_text("Problems (Ctrl+Shift+M)")
                        .clicked()
                        {
                            self.app.run(Command::Problems);
                        }
                        if chip(
                            ui,
                            &pal,
                            &format!("Ln {}, Col {} · {}%", s.line, s.col, s.cursor_pct),
                            false,
                        )
                            .on_hover_text("Go to line")
                            .clicked()
                        {
                            self.app.run(Command::GotoLine);
                        }
                        if !s.language.is_empty()
                            && chip(ui, &pal, &s.language, false)
                                .on_hover_text("Select language mode")
                                .clicked()
                        {
                            self.app.run(Command::SelectLanguage);
                        }
                        for part in [s.encoding, s.line_ending] {
                            ui.label(
                                egui::RichText::new(part)
                                    .color(col(pal.status_fg))
                                    .size(12.0),
                            );
                        }
                        if !s.indent.is_empty() {
                            ui.label(
                                egui::RichText::new(&s.indent)
                                    .color(col(pal.status_fg))
                                    .size(12.0),
                            );
                        }
                        if s.dirty {
                            ui.label(
                                egui::RichText::new("● unsaved")
                                    .color(col(pal.accent))
                                    .size(12.0),
                            );
                        }
                        if view.bookmark_count > 0
                            && chip(ui, &pal, &format!("⚑ {}", view.bookmark_count), false)
                                .on_hover_text("Next bookmark")
                                .clicked()
                        {
                            self.app.run(Command::NextBookmark);
                        }
                        if (view.zoom - 1.0).abs() > f32::EPSILON {
                            ui.label(
                                egui::RichText::new(format!("{:.0}%", view.zoom * 100.0))
                                    .color(col(pal.status_fg))
                                    .size(12.0),
                            );
                        }
                        if let Some(preview) = &view.preview {
                            ui.label(
                                egui::RichText::new(format!("{preview} preview · read-only"))
                                    .color(col(pal.status_fg))
                                    .size(12.0),
                            );
                        }
                        if !view.intelli.status.is_empty() {
                            ui.label(
                                egui::RichText::new(&view.intelli.status)
                                    .color(col(pal.status_fg))
                                    .size(12.0),
                            );
                        }
                        ui.label(
                            egui::RichText::new(s.focus)
                                .color(col(pal.status_fg))
                                .size(12.0),
                        );
                        if chip(
                            ui,
                            &pal,
                            &format!("Agent: {}", s.agent_state),
                            view.agent.visible,
                        )
                        .clicked()
                        {
                            self.app.run(Command::AgentToggle);
                        }
                        if chip(ui, &pal, &s.theme, false).clicked() {
                            self.app.run(Command::SelectTheme);
                        }
                    });
                });
            });
    }

    pub(super) fn side_panels(&mut self, ctx: &egui::Context, view: &SessionView) {
        // Derive left-panel activity from App state: opening search by any
        // route (menu, key, palette, activity icon) shows the search panel;
        // closing it returns to the explorer.
        if view.search.visible {
            self.activity = Activity::Search;
        } else if self.activity == Activity::Search {
            self.activity = Activity::Explorer;
        }
        let pal = self.app.theme.palette.clone();
        egui::SidePanel::left("activity")
            .exact_width(46.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(col(pal.sidebar_bg)))
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    for (icon, act, hint) in [
                        ("🗀", Activity::Explorer, "Explorer (Ctrl+E)"),
                        ("⌕", Activity::Search, "Search in files (Ctrl+Shift+I)"),
                        // UE-328/329: source control + test explorer.
                        ("⎇", Activity::Scm, "Source control"),
                        ("✓", Activity::Tests, "Tests"),
                        ("▦", Activity::Data, "Data table grid"),
                        ("⬤", Activity::Debug, "Debugger"),
                        ("☰", Activity::Output, "Task output"),
                        (
                            "✧",
                            Activity::Ai,
                            "AI settings (autonomy, verification, budgets)",
                        ),
                        ("🔌", Activity::Mcp, "MCP servers, tools, sampling, trace"),
                        ("⇄", Activity::A2a, "A2A peers, tasks, contracts"),
                    ] {
                        if chip(ui, &pal, icon, self.activity == act)
                            .on_hover_text(hint)
                            .clicked()
                        {
                            match act {
                                Activity::Explorer => {
                                    self.activity = act;
                                    self.app.run(Command::FocusExplorer);
                                }
                                Activity::Search => {
                                    self.app.run(Command::FindInFiles);
                                }
                                // Snapshot panels: switching only; the
                                // snapshot already carries scm/tests.
                                Activity::Scm
                                | Activity::Tests
                                | Activity::Data
                                | Activity::Debug
                                | Activity::Output
                                | Activity::Ai
                                | Activity::Mcp
                                | Activity::A2a => {
                                    self.activity = act;
                                }
                            }
                        }
                        ui.add_space(6.0);
                    }
                    if chip(ui, &pal, "✦", view.agent.visible)
                        .on_hover_text("AI agent (Ctrl+K A)")
                        .clicked()
                    {
                        self.app.run(Command::AgentToggle);
                    }
                    ui.add_space(6.0);
                    if chip(ui, &pal, ">_", !view.terminals.is_empty())
                        .on_hover_text("New terminal (Ctrl+Shift+`)")
                        .clicked()
                    {
                        self.app.run(Command::NewTerminal);
                    }
                    ui.add_space(6.0);
                    if chip(ui, &pal, "⚙", false)
                        .on_hover_text("Settings (Ctrl+,)")
                        .clicked()
                    {
                        self.app.run(Command::Settings);
                    }
                });
            });
        let show_left = view.search.visible
            || view.show_sidebar
            || matches!(
                self.activity,
                Activity::Scm
                    | Activity::Tests
                    | Activity::Data
                    | Activity::Debug
                    | Activity::Output
                    | Activity::Ai
                    | Activity::Mcp
                    | Activity::A2a
            );
        if show_left {
            egui::SidePanel::left("side")
                .resizable(true)
                .default_width(280.0)
                .min_width(180.0)
                .frame(egui::Frame::new().fill(col(pal.sidebar_bg)))
                .show(ctx, |ui| match self.activity {
                    Activity::Explorer => self.explorer_panel(ui, view),
                    Activity::Search => self.search_panel(ui, view),
                    Activity::Scm => self.scm_panel(ui, view, &pal),
                    Activity::Tests => self.tests_panel(ui, view, &pal),
                    Activity::Data => self.data_panel(ui, view, &pal),
                    Activity::Debug => self.debug_panel(ui, view, &pal),
                    Activity::Output => self.output_panel(ui, view, &pal),
                    Activity::Ai => self.ai_panel(ui, view, &pal),
                    Activity::Mcp => self.mcp_panel(ui, view, &pal),
                    Activity::A2a => self.a2a_panel(ui, view, &pal),
                });
        }
        if view.agent.visible {
            egui::SidePanel::right("agent")
                .resizable(true)
                .default_width(if view.agent.expanded { 640.0 } else { 380.0 })
                .min_width(280.0)
                .frame(egui::Frame::new().fill(col(pal.sidebar_bg)))
                .show(ctx, |ui| self.agent_panel(ui, view));
        }
        if !view.terminals.is_empty() {
            egui::TopBottomPanel::bottom("terminal")
                .resizable(true)
                .default_height(200.0)
                .min_height(90.0)
                .frame(egui::Frame::new().fill(col(pal.bg)))
                .show(ctx, |ui| self.terminal_panel(ui, view));
        }
    }
}
