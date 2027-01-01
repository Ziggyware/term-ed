//! Explorer and search sidebar panels.

use super::*;

impl DesktopApp {
    pub(super) fn explorer_panel(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "{} · {} entries{}{}",
                    view.root_name.to_uppercase(),
                    view.explorer.len(),
                    if view.status.git_changed > 0 {
                        format!(" · ±{}", view.status.git_changed)
                    } else {
                        String::new()
                    },
                    if view.status.dirty_tabs > 0 {
                        format!(" · ●{}", view.status.dirty_tabs)
                    } else {
                        String::new()
                    }
                ))
                .color(col(pal.sidebar_dim))
                .size(11.0)
                .strong(),
            )
            .on_hover_text(view.root.display().to_string());
            if chip(ui, &pal, "↻", false)
                .on_hover_text("Refresh")
                .clicked()
            {
                self.app.explorer.refresh();
            }
            if chip(ui, &pal, "+", false)
                .on_hover_text("New file")
                .clicked()
            {
                self.app.run(Command::NewFile);
            }
            if chip(ui, &pal, "⌕", false)
                .on_hover_text("Quick open (Ctrl+P)")
                .clicked()
            {
                self.app.run(Command::QuickOpen);
            }
            if chip(ui, &pal, "⊟", false)
                .on_hover_text("Collapse folders")
                .clicked()
            {
                self.app.explorer.expanded.clear();
                self.app.explorer.rebuild();
            }
        });
        ui.separator();
        // PageUp/PageDown in the explorer use the visible row count.
        let page = ((ui.available_height() / 22.0) as u16).max(1);
        self.app.layout.sidebar_list.height = page;
        let focused = view.focus == Focus::Explorer;
        let explorer_selected = view.explorer.iter().find(|r| r.selected).map(|r| r.index);
        let explorer_reveal = explorer_selected != self.last_explorer_selected;
        self.last_explorer_selected = explorer_selected;
        let mut open: Option<std::path::PathBuf> = None;
        let mut toggle: Option<usize> = None;
        let mut reveal: Option<std::path::PathBuf> = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for r in &view.explorer {
                let glyph = if r.is_dir {
                    if r.expanded { "▾" } else { "▸" }
                } else {
                    " "
                };
                // UE-319: snapshot icon (nerd_font + per-type colour),
                // same table as the TUI explorer.
                let icon = r.icon;
                let icon_color = r.icon_color;
                let name = r.name.clone();
                let depth = r.depth;
                let dirty = r.dirty;
                let archive = r.is_archive;
                let git_status = r.git_status.clone();
                let diag_count = r.diag_count;
                let resp = row(
                    ui,
                    &pal,
                    r.selected,
                    r.active,
                    focused,
                    explorer_reveal,
                    22.0,
                    |painter, rect| {
                        let mut x = rect.left() + 6.0 + depth as f32 * 14.0;
                        for d in 0..depth {
                            let gx = rect.left() + 12.0 + d as f32 * 14.0;
                            painter.line_segment(
                                [Pos2::new(gx, rect.top()), Pos2::new(gx, rect.bottom())],
                                Stroke::new(1.0_f32, col(pal.indent_guide)),
                            );
                        }
                        painter.text(
                            Pos2::new(x, rect.center().y),
                            Align2::LEFT_CENTER,
                            glyph,
                            FontId::proportional(12.0),
                            col(pal.sidebar_dim),
                        );
                        x += 14.0;
                        painter.text(
                            Pos2::new(x, rect.center().y),
                            Align2::LEFT_CENTER,
                            icon,
                            FontId::proportional(12.0),
                            col(icon_color),
                        );
                        x += 20.0;
                        painter.text(
                            Pos2::new(x, rect.center().y),
                            Align2::LEFT_CENTER,
                            &name,
                            FontId::proportional(13.0),
                            if r.active {
                                col(pal.accent)
                            } else {
                                col(pal.sidebar_fg)
                            },
                        );
                        if archive {
                            painter.text(
                                Pos2::new(rect.right() - 34.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                "ZIP",
                                FontId::proportional(10.0),
                                col(pal.sidebar_dim),
                            );
                        }
                        if dirty {
                            painter.circle_filled(
                                Pos2::new(rect.right() - 10.0, rect.center().y),
                                3.5,
                                col(pal.accent),
                            );
                        }
                        // Git + diagnostic badges (real per-file state).
                        let mut badge = git_status.clone();
                        if diag_count > 0 {
                            if !badge.is_empty() {
                                badge.push(' ');
                            }
                            badge.push_str(&format!("⚠{diag_count}"));
                        }
                        if !badge.is_empty() {
                            painter.text(
                                Pos2::new(rect.right() - 20.0, rect.center().y),
                                Align2::RIGHT_CENTER,
                                &badge,
                                FontId::proportional(11.0),
                                col(pal.warning),
                            );
                        }
                    },
                );
                let resp = resp.on_hover_text(r.path.display().to_string());
                if resp.clicked() {
                    self.app.explorer.selected = r.index;
                    self.app.focus = Focus::Explorer;
                    if r.is_dir || r.is_archive {
                        toggle = Some(r.index);
                    } else {
                        open = Some(r.path.clone());
                    }
                }
                let path = r.path.clone();
                let is_dir = r.is_dir;
                resp.context_menu(|ui| {
                    if chip(ui, &pal, "Open", false).clicked() {
                        if is_dir {
                            toggle = Some(r.index);
                        } else {
                            open = Some(path.clone());
                        }
                        ui.close();
                    }
                    if chip(ui, &pal, "Reveal in explorer", false).clicked() {
                        reveal = Some(path.clone());
                        ui.close();
                    }
                    if chip(ui, &pal, "Copy path", false).clicked() {
                        ui.ctx().copy_text(path.display().to_string());
                        ui.close();
                    }
                    if chip(ui, &pal, "Search in files", false).clicked() {
                        self.app.run(Command::FindInFiles);
                        ui.close();
                    }
                    // UE-215: invented AI entries for the clicked file.
                    if !is_dir {
                        for entry in self
                            .app
                            .ai_entries_for_file(&path, crate::core::ai_menu::MenuOrigin::Explorer)
                        {
                            if chip(ui, &pal, &entry.title, false)
                                .on_hover_text(entry.hint())
                                .clicked()
                            {
                                self.app.run_invented_ai(&entry);
                                ui.close();
                            }
                        }
                    }
                });
            }
        });
        if let Some(idx) = toggle {
            self.app.explorer.toggle(idx);
        }
        if let Some(path) = reveal {
            self.app.explorer.reveal(&path);
            self.app.focus = Focus::Explorer;
        }
        if let Some(path) = open {
            self.app.open_file(&path);
            self.scroll_top = 0;
            self.scroll_col = 0;
        }
    }

    pub(super) fn search_panel(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        let s = &view.search;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new({
                    let files = s.rows.iter().filter(|r| r.is_file).count();
                    let matches = s.rows.iter().filter(|r| !r.is_file).count();
                    let base = if s.replace {
                        "SEARCH & REPLACE"
                    } else {
                        "SEARCH"
                    };
                    if matches > 0 {
                        format!("{base} · {matches} matches in {files} files")
                    } else {
                        base.to_string()
                    }
                })
                .color(col(pal.sidebar_dim))
                .size(11.0)
                .strong(),
            );
            if chip(ui, &pal, "✕", false)
                .on_hover_text("Close (Esc)")
                .clicked()
            {
                self.app.search.visible = false;
                self.app.focus = Focus::Editor;
            }
        });
        let fields: [(&str, &str, SearchField); 6] = [
            ("query", "Search…", SearchField::Query),
            ("replace", "Replace…", SearchField::Replace),
            ("root", "Where (empty = project)", SearchField::Root),
            ("dirs", "Dirs src;!bin", SearchField::Dirs),
            ("filter", "Files *.rs;!*.toml", SearchField::Filter),
            ("limit", "Limit", SearchField::Limit),
        ];
        for (name, placeholder, field) in fields {
            if name == "replace" && !s.replace {
                continue;
            }
            let value = match name {
                "query" => &s.query,
                "replace" => &s.replacement,
                "root" => &s.root,
                "dirs" => &s.dirs,
                "filter" => &s.filter,
                _ => &s.limit,
            };
            let focused = s.field == name && view.focus == Focus::Search;
            let text = if value.is_empty() {
                placeholder.to_owned()
            } else if focused {
                format!("{value}▏")
            } else {
                value.clone()
            };
            let resp = row(
                ui,
                &pal,
                focused,
                false,
                focused,
                false,
                24.0,
                |painter, rect| {
                    painter.text(
                        Pos2::new(rect.left() + 8.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        &text,
                        FontId::proportional(13.0),
                        if value.is_empty() {
                            col(pal.sidebar_dim)
                        } else {
                            col(pal.fg)
                        },
                    );
                },
            );
            if resp.clicked() {
                self.app.search.field = field;
                self.app.focus = Focus::Search;
            }
        }
        ui.horizontal(|ui| {
            for (label, flag) in [
                ("Aa", s.case_sensitive),
                ("Word", s.whole_word),
                (".*", s.regex),
            ] {
                if chip(ui, &pal, label, flag).clicked() {
                    match label {
                        "Aa" => self.app.search.case_sensitive = !flag,
                        "Word" => self.app.search.whole_word = !flag,
                        _ => self.app.search.regex = !flag,
                    }
                    self.app.focus = Focus::Search;
                }
            }
            if s.replace
                && chip(ui, &pal, "Replace all", false)
                    .on_hover_text("Ctrl+Enter in search")
                    .clicked()
            {
                self.app.focus = Focus::Search;
                input::apply_key(
                    &mut self.app,
                    KeyInput {
                        key: Key::Enter,
                        modifiers: Modifiers {
                            ctrl: true,
                            ..Default::default()
                        },
                    },
                );
            }
        });
        if !s.status.is_empty() {
            ui.label(
                egui::RichText::new(&s.status)
                    .color(if s.error {
                        col(pal.error)
                    } else {
                        col(pal.sidebar_dim)
                    })
                    .size(12.0),
            );
        }
        ui.separator();
        if s.rows.is_empty() {
            ui.label(
                egui::RichText::new(if s.query.is_empty() {
                    "Type to search the project. Enter opens a hit."
                } else {
                    "No results."
                })
                .color(col(pal.sidebar_dim))
                .size(12.0),
            );
        }
        let focused = view.focus == Focus::Search;
        let mut open_hit: Option<(usize, usize)> = None;
        let mut replace_hit: Option<(usize, usize)> = None;
        let mut toggle_file: Option<std::path::PathBuf> = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for r in &s.rows {
                if r.is_file {
                    let label = format!(
                        "{} {}  ({})",
                        if r.collapsed { "▸" } else { "▾" },
                        r.rel,
                        r.count
                    );
                    let resp = row(
                        ui,
                        &pal,
                        r.selected,
                        false,
                        focused,
                        false,
                        22.0,
                        |painter, rect| {
                            painter.text(
                                Pos2::new(rect.left() + 6.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                &label,
                                FontId::proportional(12.5),
                                col(pal.accent),
                            );
                        },
                    );
                    if resp.clicked() {
                        toggle_file = Some(r.path.clone());
                    }
                } else {
                    let text = r.text.trim().to_owned();
                    let line_no = r.line + 1;
                    let resp = row(
                        ui,
                        &pal,
                        r.selected,
                        false,
                        focused,
                        false,
                        22.0,
                        |painter, rect| {
                            painter.text(
                                Pos2::new(rect.left() + 22.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                format!("{line_no}: {text}"),
                                FontId::monospace(12.0),
                                col(pal.sidebar_fg),
                            );
                        },
                    );
                    if resp.clicked() {
                        open_hit = Some((r.file_index, r.match_index));
                    }
                    {
                        let (fi, mi) = (r.file_index, r.match_index);
                        let show_replace = s.replace;
                        let hit_path = r.path.clone();
                        let hit_line = r.line;
                        let hit_text = r.text.clone();
                        let query = s.query.clone();
                        resp.context_menu(|ui| {
                            if show_replace && chip(ui, &pal, "Replace this match", false).clicked()
                            {
                                replace_hit = Some((fi, mi));
                                ui.close();
                            }
                            // UE-217: invented AI entries for this match.
                            for entry in self
                                .app
                                .ai_entries_for_search(&hit_path, &query, hit_line, &hit_text)
                            {
                                if chip(ui, &pal, &entry.title, false)
                                    .on_hover_text(entry.hint())
                                    .clicked()
                                {
                                    self.app.run_invented_ai(&entry);
                                    ui.close();
                                }
                            }
                        });
                    }
                }
            }
        });
        if let Some(path) = toggle_file {
            if !self.app.search.collapsed.remove(&path) {
                self.app.search.collapsed.insert(path);
            }
        }
        if let Some((fi, mi)) = replace_hit {
            self.app.search_replace_one(fi, mi);
        }
        if let Some((fi, mi)) = open_hit {
            self.app.search.selected = Some((fi, mi));
            self.app.open_search_hit(fi, mi);
            self.scroll_top = self.app.editor().map(|e| e.scroll_line).unwrap_or(0);
        }
    }
}
