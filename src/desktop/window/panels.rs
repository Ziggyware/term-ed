//! Activity panels: source control, tests, data, debug and output.

use super::*;

impl DesktopApp {
    /// UE-328: source-control panel, painted from the snapshot only
    /// (view.scm); actions go through the existing SCM commands.
    pub(super) fn scm_panel(&mut self, ui: &mut egui::Ui, view: &SessionView, pal: &Palette) {
        let scm = &view.scm;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("SOURCE CONTROL")
                    .color(col(pal.sidebar_dim))
                    .size(11.0)
                    .strong(),
            );
            if chip(ui, pal, "↻", false)
                .on_hover_text("Refresh status")
                .clicked()
            {
                self.app.run(Command::ScmStatus);
            }
        });
        ui.label(
            egui::RichText::new(match &scm.branch {
                Some(branch) => format!("⎇ {branch}"),
                None => "⎇ no branch".to_owned(),
            })
            .color(col(pal.accent))
            .size(13.0)
            .strong(),
        );
        ui.horizontal_wrapped(|ui| {
            if chip(ui, pal, "Stage all", false).clicked() {
                self.app.run(Command::ScmStageAll);
            }
            if chip(ui, pal, "Commit", false).clicked() {
                self.app.run(Command::ScmCommit);
            }
            if chip(ui, pal, "Stash", false)
                .on_hover_text("Stash push")
                .clicked()
            {
                self.app.run(Command::ScmStashPush);
            }
        });
        ui.separator();
        if scm.rows.is_empty() {
            ui.label(
                egui::RichText::new(if scm.branch.is_some() {
                    "No changes. Working tree clean."
                } else {
                    "No repository / no changes."
                })
                .color(col(pal.sidebar_dim))
                .size(12.0),
            );
            return;
        }
        // Conflicts first (they block everything), then staged, then
        // unstaged changes — same grouping as the TUI SCM list.
        let groups = ["Merge conflicts", "Staged changes", "Changes"];
        let mut clicked = false;
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (group_idx, title) in groups.iter().enumerate() {
                let rows: Vec<_> = scm
                    .rows
                    .iter()
                    .filter(|r| match group_idx {
                        0 => r.conflict,
                        1 => r.staged && !r.conflict,
                        _ => !r.staged && !r.conflict,
                    })
                    .collect();
                if rows.is_empty() {
                    continue;
                }
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(format!("{title}  ({})", rows.len()))
                        .color(col(pal.sidebar_dim))
                        .size(11.0)
                        .strong(),
                );
                for r in rows {
                    let path: &str = &r.path;
                    let status: &str = &r.status;
                    let status_color = if r.conflict {
                        col(pal.error)
                    } else if status.contains('A') {
                        col(pal.diff_added)
                    } else if status.contains('D') {
                        col(pal.diff_deleted)
                    } else if status.contains('M') || status.contains('R') {
                        col(pal.diff_modified)
                    } else {
                        col(pal.sidebar_dim)
                    };
                    let (dir, name) = match path.rfind('/') {
                        Some(i) => (&path[..i + 1], &path[i + 1..]),
                        None => ("", path),
                    };
                    let name = name.to_owned();
                    let dir = dir.to_owned();
                    let status_text = status.trim().to_owned();
                    let resp = row(
                        ui,
                        pal,
                        false,
                        false,
                        false,
                        false,
                        22.0,
                        |painter, rect| {
                            // Status chip: tinted pill, status letter(s).
                            let chip_rect = Rect::from_min_size(
                                Pos2::new(rect.left() + 6.0, rect.center().y - 8.0),
                                Vec2::new(30.0, 16.0),
                            );
                            painter.rect_filled(chip_rect, 4.0, tint(status_color, 48));
                            painter.text(
                                chip_rect.center(),
                                Align2::CENTER_CENTER,
                                &status_text,
                                FontId::monospace(11.0),
                                status_color,
                            );
                            painter.text(
                                Pos2::new(rect.left() + 42.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                &name,
                                FontId::proportional(13.0),
                                col(pal.sidebar_fg),
                            );
                            if !dir.is_empty() {
                                let name_w = painter
                                    .layout_no_wrap(
                                        name.clone(),
                                        FontId::proportional(13.0),
                                        col(pal.sidebar_fg),
                                    )
                                    .size()
                                    .x;
                                painter.text(
                                    Pos2::new(rect.left() + 48.0 + name_w, rect.center().y),
                                    Align2::LEFT_CENTER,
                                    &dir,
                                    FontId::proportional(11.0),
                                    col(pal.sidebar_dim),
                                );
                            }
                        },
                    );
                    if resp.on_hover_text(path.to_owned()).clicked() {
                        clicked = true;
                    }
                }
            }
        });
        if clicked {
            self.app.run(Command::ScmStatus);
        }
    }

    /// UE-329: test panel, painted from the snapshot only
    /// (view.tests); actions go through the existing test commands.
    pub(super) fn tests_panel(&mut self, ui: &mut egui::Ui, view: &SessionView, pal: &Palette) {
        let tests = &view.tests;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("TESTS")
                    .color(col(pal.sidebar_dim))
                    .size(11.0)
                    .strong(),
            );
            if chip(ui, pal, "▶ Run all", false).clicked() {
                self.app.run(Command::TestRunAll);
            }
            if chip(ui, pal, "↻ Failed", false)
                .on_hover_text("Re-run failed tests")
                .clicked()
            {
                self.app.run(Command::TestRerunFailed);
            }
        });
        // Summary chips: pass / fail / ignored counts from the snapshot.
        ui.horizontal_wrapped(|ui| {
            for (text, color) in [
                (format!("✓ {} passed", tests.passed), col(pal.success)),
                (format!("✕ {} failed", tests.failed), col(pal.error)),
                (format!("○ {} ignored", tests.ignored), col(pal.sidebar_dim)),
            ] {
                let galley =
                    ui.painter()
                        .layout_no_wrap(text.clone(), FontId::proportional(12.0), color);
                let (rect, _) =
                    ui.allocate_exact_size(galley.size() + Vec2::new(14.0, 6.0), Sense::hover());
                ui.painter().rect_filled(rect, 8.0, tint(color, 40));
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    &text,
                    FontId::proportional(12.0),
                    color,
                );
            }
        });
        ui.separator();
        if tests.rows.is_empty() {
            ui.label(
                egui::RichText::new("No test results yet. Run all to populate.")
                    .color(col(pal.sidebar_dim))
                    .size(12.0),
            );
            return;
        }
        let mut clicked = false;
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for r in &tests.rows {
                let name: &str = &r.name;
                let status: &str = &r.status;
                let detail: &str = &r.detail;
                let lower = status.to_ascii_lowercase();
                let (glyph, color) = if lower.contains("pass") || lower == "ok" {
                    ("✓", col(pal.success))
                } else if lower.contains("fail") || lower.contains("error") {
                    ("✕", col(pal.error))
                } else if lower.contains("ignor") || lower.contains("skip") {
                    ("○", col(pal.sidebar_dim))
                } else if lower.contains("run") {
                    ("◐", col(pal.warning))
                } else {
                    ("•", col(pal.sidebar_dim))
                };
                let name = name.to_owned();
                let detail = detail.to_owned();
                let hover = if detail.is_empty() {
                    format!("{name} — {status}")
                } else {
                    format!("{name} — {status}: {detail}")
                };
                let resp = row(
                    ui,
                    pal,
                    false,
                    false,
                    false,
                    false,
                    22.0,
                    |painter, rect| {
                        painter.text(
                            Pos2::new(rect.left() + 8.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            glyph,
                            FontId::proportional(13.0),
                            color,
                        );
                        painter.text(
                            Pos2::new(rect.left() + 26.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            &name,
                            FontId::proportional(12.5),
                            col(pal.sidebar_fg),
                        );
                        if !detail.is_empty() {
                            painter.text(
                                Pos2::new(rect.right() - 6.0, rect.center().y),
                                Align2::RIGHT_CENTER,
                                &detail,
                                FontId::proportional(11.0),
                                col(pal.sidebar_dim),
                            );
                        }
                    },
                );
                if resp.on_hover_text(hover).clicked() {
                    clicked = true;
                }
            }
        });
        if clicked {
            self.app.run(Command::TestExplorer);
        }
    }

    /// UE-345: data-table grid panel (snapshot-only painting).
    pub(super) fn data_panel(&mut self, ui: &mut egui::Ui, view: &SessionView, pal: &Palette) {
        let grid = &view.data_grid;
        ui.label(
            egui::RichText::new("DATA")
                .color(col(pal.sidebar_dim))
                .size(11.0)
                .strong(),
        );
        if grid.headers.is_empty() {
            ui.label(
                egui::RichText::new(
                    "No table loaded. Open a CSV/TSV/JSONL and run Data: Table Grid Panel.",
                )
                .color(col(pal.sidebar_dim))
                .size(12.0),
            );
            if chip(ui, pal, "Load table", false).clicked() {
                self.app.run(Command::DataGridPanel);
            }
            return;
        }
        ui.label(
            egui::RichText::new(format!("{} · {} rows", grid.source, grid.total_rows))
                .color(col(pal.accent))
                .size(12.0)
                .strong(),
        );
        ui.horizontal_wrapped(|ui| {
            if chip(ui, pal, "Sort / columns", false).clicked() {
                self.app.run(Command::DataTableSort);
            }
            if chip(ui, pal, "Query (SQL)", false).clicked() {
                self.app.run(Command::DataTableQuery);
            }
            if chip(ui, pal, "Export", false).clicked() {
                self.app.run(Command::DataTableExport);
            }
        });
        ui.separator();
        egui::ScrollArea::both().show(ui, |ui| {
            egui::Grid::new("data-grid")
                .striped(true)
                .spacing([14.0, 3.0])
                .show(ui, |ui| {
                    for h in &grid.headers {
                        ui.label(
                            egui::RichText::new(h)
                                .color(col(pal.accent))
                                .size(12.0)
                                .strong(),
                        );
                    }
                    ui.end_row();
                    for row in &grid.rows {
                        for cell in row {
                            ui.label(
                                egui::RichText::new(cell)
                                    .color(col(pal.sidebar_fg))
                                    .size(12.0),
                            );
                        }
                        ui.end_row();
                    }
                });
            if grid.total_rows > grid.rows.len() {
                ui.label(
                    egui::RichText::new(format!(
                        "… {} more rows (snapshot cap)",
                        grid.total_rows - grid.rows.len()
                    ))
                    .color(col(pal.sidebar_dim))
                    .size(11.0),
                );
            }
        });
    }

    /// UE-346: debugger panel — session, stopped line, breakpoints, watch.
    pub(super) fn debug_panel(&mut self, ui: &mut egui::Ui, view: &SessionView, pal: &Palette) {
        let dbg = &view.debug;
        ui.label(
            egui::RichText::new("RUN AND DEBUG")
                .color(col(pal.sidebar_dim))
                .size(11.0)
                .strong(),
        );
        ui.label(
            egui::RichText::new(format!("Session: {}", dbg.session_label))
                .color(col(pal.accent))
                .size(12.0)
                .strong(),
        );
        if let Some(stopped) = &dbg.stopped {
            ui.label(
                egui::RichText::new(format!("⬤ stopped at {stopped}"))
                    .color(col(pal.warning))
                    .size(12.0),
            );
        }
        ui.horizontal_wrapped(|ui| {
            if chip(ui, pal, "Launch live", false).clicked() {
                self.app.run(Command::DebugLaunchLive);
            }
            if chip(ui, pal, "Continue", false).clicked() {
                self.app.run(Command::DebugContinue);
            }
            if chip(ui, pal, "Step over", false).clicked() {
                self.app.run(Command::DebugStepOver);
            }
            if chip(ui, pal, "Step in", false).clicked() {
                self.app.run(Command::DebugStepIn);
            }
            if chip(ui, pal, "Step out", false).clicked() {
                self.app.run(Command::DebugStepOut);
            }
            if chip(ui, pal, "Stop", false).clicked() {
                self.app.run(Command::DebugStop);
            }
        });
        ui.separator();
        ui.label(
            egui::RichText::new(format!("BREAKPOINTS ({})", dbg.breakpoints.len()))
                .color(col(pal.sidebar_dim))
                .size(11.0)
                .strong(),
        );
        egui::ScrollArea::vertical()
            .id_salt("dbg-bps")
            .max_height(220.0)
            .show(ui, |ui| {
                if dbg.breakpoints.is_empty() {
                    ui.label(
                        egui::RichText::new("None. Toggle one at the caret.")
                            .color(col(pal.sidebar_dim))
                            .size(12.0),
                    );
                }
                for bp in &dbg.breakpoints {
                    ui.label(
                        egui::RichText::new(format!("⬤ {bp}"))
                            .color(col(pal.error))
                            .size(12.0),
                    );
                }
            });
        ui.separator();
        ui.label(
            egui::RichText::new(format!("WATCH ({})", dbg.watches.len()))
                .color(col(pal.sidebar_dim))
                .size(11.0)
                .strong(),
        );
        egui::ScrollArea::vertical()
            .id_salt("dbg-watch")
            .show(ui, |ui| {
                if dbg.watches.is_empty() {
                    ui.label(
                        egui::RichText::new("No watch expressions.")
                            .color(col(pal.sidebar_dim))
                            .size(12.0),
                    );
                }
                for w in &dbg.watches {
                    ui.label(
                        egui::RichText::new(w)
                            .color(col(pal.sidebar_fg))
                            .size(12.0)
                            .monospace(),
                    );
                }
            });
    }

    /// UE-347: task output channel panel.
    pub(super) fn output_panel(&mut self, ui: &mut egui::Ui, view: &SessionView, pal: &Palette) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("TASK OUTPUT")
                    .color(col(pal.sidebar_dim))
                    .size(11.0)
                    .strong(),
            );
            if chip(ui, pal, "Problems", false).clicked() {
                self.app.run(Command::TaskProblems);
            }
            if chip(ui, pal, "Watch", false).clicked() {
                self.app.run(Command::TaskWatchToggle);
            }
        });
        ui.separator();
        if view.task_output.is_empty() {
            ui.label(
                egui::RichText::new("No task output yet. Run a task to populate the channel.")
                    .color(col(pal.sidebar_dim))
                    .size(12.0),
            );
            return;
        }
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for line in &view.task_output {
                    ui.label(
                        egui::RichText::new(line)
                            .color(col(pal.sidebar_fg))
                            .size(11.5)
                            .monospace(),
                    );
                }
            });
    }
}
