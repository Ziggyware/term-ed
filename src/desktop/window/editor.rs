//! Editor surface: tabs, find bar, welcome, previews and text painting.

use super::*;

impl DesktopApp {
    pub(super) fn tabs_and_crumbs(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        let mut activate: Option<usize> = None;
        let mut close: Option<usize> = None;
        let mut pin: Option<usize> = None;
        egui::ScrollArea::horizontal().show(ui, |ui| {
            ui.horizontal(|ui| {
                for tab in &view.tabs {
                    let mut label = format!(
                        "{}{}{}{}",
                        if tab.pinned { "📌 " } else { "" },
                        if tab.read_only { "🔒 " } else { "" },
                        tab.title,
                        if tab.dirty { " ●" } else { "" }
                    );
                    if tab.errors > 0 {
                        label.push_str(&format!(" ✖{}", tab.errors));
                    }
                    if tab.warnings > 0 {
                        label.push_str(&format!(" ⚠{}", tab.warnings));
                    }
                    let hover = format!(
                        "{}\n{} lines{}{}",
                        tab.path
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| tab.title.clone()),
                        tab.lines,
                        if tab.dirty { " · unsaved" } else { "" },
                        if tab.errors + tab.warnings > 0 {
                            format!(" · ✖{} ⚠{}", tab.errors, tab.warnings)
                        } else {
                            String::new()
                        }
                    );
                    let resp = chip(ui, &pal, &label, tab.active).on_hover_text(hover);
                    if tab.active && self.last_tab_revealed != tab.index {
                        self.last_tab_revealed = tab.index;
                        resp.scroll_to_me(Some(egui::Align::Center));
                    }
                    if resp.clicked() {
                        activate = Some(tab.index);
                    }
                    if resp.middle_clicked() {
                        close = Some(tab.index);
                    }
                    let idx = tab.index;
                    let tab_path = tab.path.clone();
                    resp.context_menu(|ui| {
                        if chip(ui, &pal, "Close", false).clicked() {
                            close = Some(idx);
                            ui.close();
                        }
                        if chip(ui, &pal, "Pin / unpin", false).clicked() {
                            pin = Some(idx);
                            ui.close();
                        }
                        if chip(ui, &pal, "Close saved editors", false).clicked() {
                            self.app.run(Command::CloseSavedEditors);
                            ui.close();
                        }
                        if chip(ui, &pal, "Reveal in explorer", false).clicked() {
                            activate = Some(idx);
                            self.app.run(Command::RevealInExplorer);
                            ui.close();
                        }
                        // UE-216: invented AI entries for this tab's file.
                        if let Some(path) = &tab_path {
                            for entry in self
                                .app
                                .ai_entries_for_file(path, crate::core::ai_menu::MenuOrigin::Tab)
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
                    if chip(ui, &pal, "✕", false)
                        .on_hover_text("Close tab")
                        .clicked()
                    {
                        close = Some(tab.index);
                    }
                }
                if chip(ui, &pal, "+", false)
                    .on_hover_text("New file (Ctrl+N)")
                    .clicked()
                {
                    self.app.run(Command::NewFile);
                }
            });
        });
        if let Some(idx) = pin {
            self.app.active = idx;
            self.app.run(Command::TogglePinTab);
        }
        if let Some(idx) = activate {
            self.app.active = idx;
            self.app.focus = Focus::Editor;
            self.scroll_top = self.app.editor().map(|e| e.scroll_line).unwrap_or(0);
            self.scroll_col = 0;
        }
        if let Some(idx) = close {
            self.app.active = idx;
            self.app.focus = Focus::Editor;
            self.app.run(Command::CloseTab);
        }
        if !view.crumb_paths.is_empty() {
            ui.horizontal(|ui| {
                let last = view.crumb_paths.len() - 1;
                for (i, (name, path)) in view.crumb_paths.iter().enumerate() {
                    if i > 0 {
                        ui.label(
                            egui::RichText::new("›")
                                .color(col(pal.sidebar_dim))
                                .size(12.0),
                        );
                    }
                    if chip(ui, &pal, name, i == last)
                        .on_hover_text(path.display().to_string())
                        .clicked()
                    {
                        if i == last {
                            self.app.run(Command::RevealInExplorer);
                        } else {
                            self.activity = Activity::Explorer;
                            self.app.explorer.reveal(path);
                            self.app.focus = Focus::Explorer;
                        }
                    }
                }
                if let Some(tab) = view.tabs.iter().find(|t| t.active) {
                    let s = &view.status;
                    let mut facts = format!("{} lines", tab.lines);
                    if !s.language.is_empty() {
                        facts.push_str(&format!(" · {}", s.language));
                    }
                    if s.git_changed > 0 {
                        facts.push_str(&format!(" · ±{} changed", s.git_changed));
                    }
                    if tab.errors + tab.warnings > 0 {
                        facts.push_str(&format!(" · ✖{} ⚠{}", tab.errors, tab.warnings));
                    }
                    if tab.dirty {
                        facts.push_str(" · ● unsaved");
                    }
                    ui.label(
                        egui::RichText::new(facts)
                            .color(col(pal.sidebar_dim))
                            .size(12.0),
                    );
                }
            });
        }
    }

    pub(super) fn find_bar(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        if !view.find.visible {
            return;
        }
        let pal = self.app.theme.palette.clone();
        egui::ScrollArea::horizontal().show(ui, |ui| {
            ui.horizontal(|ui| {
                let query = if view.find.query.is_empty() {
                    "Find…".to_owned()
                } else {
                    format!(
                        "{}{}",
                        view.find.query,
                        if view.find.on_replace { "" } else { "▏" }
                    )
                };
                if chip(ui, &pal, &query, !view.find.on_replace).clicked() {
                    self.app.focus = Focus::Find;
                    self.app.find.on_replace = false;
                }
                if view.find.show_replace {
                    let replace = if view.find.replace.is_empty() {
                        "Replace…".to_owned()
                    } else {
                        format!(
                            "{}{}",
                            view.find.replace,
                            if view.find.on_replace { "▏" } else { "" }
                        )
                    };
                    if chip(ui, &pal, &replace, view.find.on_replace).clicked() {
                        self.app.focus = Focus::Find;
                        self.app.find.on_replace = true;
                    }
                    if chip(ui, &pal, "Replace", false)
                        .on_hover_text("Replace current match")
                        .clicked()
                    {
                        self.app.focus = Focus::Find;
                        self.app.find.on_replace = true;
                        input::apply_key(&mut self.app, KeyInput::plain(Key::Enter));
                    }
                    if chip(ui, &pal, "Replace all", false).clicked() {
                        self.app.focus = Focus::Find;
                        self.app.find.on_replace = true;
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
                }
                let count = match view.find.current {
                    Some(i) => format!("{}/{}", i + 1, view.find.match_count),
                    None => format!("{} matches", view.find.match_count),
                };
                ui.label(
                    egui::RichText::new(if view.find.error {
                        "invalid pattern".to_owned()
                    } else {
                        count
                    })
                    .color(col(pal.sidebar_dim))
                    .size(12.0),
                );
                if chip(ui, &pal, "↑", false)
                    .on_hover_text("Previous match")
                    .clicked()
                {
                    self.app.run(Command::FindPrev);
                }
                if chip(ui, &pal, "↓", false)
                    .on_hover_text("Next match")
                    .clicked()
                {
                    self.app.run(Command::FindNext);
                }
                for (label, flag) in [
                    ("Aa", view.find.case_sensitive),
                    ("Word", view.find.whole_word),
                    (".*", view.find.regex),
                ] {
                    if chip(ui, &pal, label, flag).clicked() {
                        match label {
                            "Aa" => self.app.find.case_sensitive = !flag,
                            "Word" => self.app.find.whole_word = !flag,
                            _ => self.app.find.regex = !flag,
                        }
                        self.app.update_find();
                    }
                }
                if chip(ui, &pal, "✕", false).clicked() {
                    input::apply_key(&mut self.app, KeyInput::plain(Key::Escape));
                }
            });
        });
    }

    fn welcome(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        ui.vertical_centered(|ui| {
            ui.add_space(60.0);
            ui.label(
                egui::RichText::new("term-ed")
                    .color(col(pal.accent))
                    .size(34.0)
                    .strong(),
            );
            ui.label(
                egui::RichText::new(&view.root_name)
                    .color(col(pal.sidebar_dim))
                    .size(14.0),
            );
            ui.add_space(18.0);
            for (label, cmd) in [
                ("Quick open  Ctrl+P", Command::QuickOpen),
                ("New file  Ctrl+N", Command::NewFile),
                ("Command palette  Ctrl+Shift+P", Command::CommandPalette),
                ("Search in files  Ctrl+Shift+I", Command::FindInFiles),
                ("AI agent  Ctrl+K A", Command::AgentToggle),
                ("Settings  Ctrl+,", Command::Settings),
            ] {
                if chip(ui, &pal, label, false).clicked() {
                    self.app.run(cmd);
                }
                ui.add_space(4.0);
            }
            if !view.recent_files.is_empty() {
                ui.add_space(14.0);
                ui.label(
                    egui::RichText::new("RECENT")
                        .color(col(pal.sidebar_dim))
                        .size(11.0)
                        .strong(),
                );
                let mut open: Option<std::path::PathBuf> = None;
                for rel in view.recent_files.iter().take(10) {
                    if chip(ui, &pal, rel, false).clicked() {
                        open = Some(view.root.join(rel));
                    }
                }
                if let Some(path) = open {
                    self.app.open_file(&path);
                    self.scroll_top = 0;
                }
            }
        });
    }

    /// UE-230: editor right-click menu — static edit actions plus the
    /// invented AI entries for the caret context (UE-201..UE-220),
    /// following the explorer/tab/search menu pattern. Entries are
    /// generated inside the closure so menu-open is the only cost.
    fn editor_context_menu(&mut self, resp: &egui::Response, pal: &Palette) {
        resp.context_menu(|ui| {
            for (label, cmd, hint) in [
                ("Cut", Command::Cut, "Ctrl+X"),
                ("Copy", Command::Copy, "Ctrl+C"),
                ("Paste", Command::Paste, "Ctrl+V"),
                ("Select All", Command::SelectAll, "Ctrl+A"),
                ("Find", Command::Find, "Ctrl+F"),
                ("Go to Definition", Command::GotoDefinition, "F12"),
            ] {
                if chip(ui, pal, label, false).on_hover_text(hint).clicked() {
                    self.app.run(cmd);
                    ui.close();
                }
            }
            let invented = self
                .app
                .invented_ai_entries_enriched(crate::core::ai_menu::MenuOrigin::Editor);
            if !invented.is_empty() {
                ui.separator();
                for entry in &invented {
                    if chip(ui, pal, &entry.title, false)
                        .on_hover_text(entry.hint())
                        .clicked()
                    {
                        let entry = entry.clone();
                        self.app.run_invented_ai(&entry);
                        ui.close();
                    }
                }
            }
        });
    }

    /// UE-232/233: paint an image/archive preview instead of editor
    /// text. Returns true when a preview owned the surface.
    fn paint_preview(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        pal: &Palette,
        line_h: f32,
        resp: &egui::Response,
    ) -> bool {
        let kind = match self.app.editor().and_then(|e| e.doc.preview.as_ref()) {
            Some(crate::document::Preview::Image(_)) => 1,
            Some(crate::document::Preview::Archive(_)) => 2,
            _ => return false,
        };
        if kind == 1 {
            self.paint_image_preview(ui, rect, pal, resp);
        } else {
            self.paint_archive_preview(ui, rect, pal, line_h);
        }
        true
    }

    /// UE-232: actual image, fit-to-rect (aspect preserved, centred),
    /// honouring the view's zoom/pan/actual-size state, with mouse
    /// gestures: drag pans (image follows the pointer), wheel/pinch
    /// zooms anchored at the pointer, double-click toggles
    /// fit <-> actual size. The texture is cached by
    /// (path, width, height) and downscaled to a 2048 cap.
    fn paint_image_preview(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        pal: &Palette,
        resp: &egui::Response,
    ) {
        // UE-232 gestures, applied to the live view before painting
        // so this frame already shows the result. Wheel deltas are
        // accumulated in egui temp data (no DesktopApp field): one
        // half-octave step per 40 points of scroll, anchored at the
        // pointer so the image point under it stays put.
        {
            let caption_h = 30.0;
            let avail = Rect::from_min_max(
                rect.min + Vec2::new(16.0, 16.0),
                Pos2::new(rect.right() - 16.0, rect.bottom() - caption_h),
            );
            let (scroll_y, zoom_delta, hover) = ui.input(|i| {
                (
                    i.smooth_scroll_delta.y,
                    i.zoom_delta(),
                    i.pointer.hover_pos(),
                )
            });
            let hover = hover.filter(|p| rect.contains(*p));
            if hover.is_some() {
                ui.ctx().set_cursor_icon(if resp.dragged() {
                    egui::CursorIcon::Grabbing
                } else {
                    egui::CursorIcon::Grab
                });
            }
            let wheel_id = egui::Id::new("ue232-image-wheel");
            let mut accum: f32 = ui.ctx().data(|d| d.get_temp(wheel_id).unwrap_or(0.0));
            if hover.is_some() {
                accum += scroll_y;
            } else {
                accum = 0.0;
            }
            let mut steps = (accum / 40.0).trunc() as i8;
            if zoom_delta > 1.0 {
                steps += 1;
            } else if zoom_delta < 1.0 {
                steps -= 1;
            }
            accum -= f32::from(steps) * 40.0;
            ui.ctx().data_mut(|d| d.insert_temp(wheel_id, accum));
            let drag = if resp.dragged() {
                resp.drag_delta()
            } else {
                Vec2::ZERO
            };
            if (drag != Vec2::ZERO || steps != 0 || resp.double_clicked())
                && let Some(editor) = self.app.editors.get_mut(self.app.active)
                && let Some(crate::document::Preview::Image(view)) = editor.doc.preview.as_mut()
            {
                if resp.double_clicked() {
                    if view.actual_pixels || view.zoom != 0 {
                        view.fit();
                    } else {
                        view.actual_size();
                    }
                }
                if drag != Vec2::ZERO {
                    view.drag_pan(drag.x.round() as i32, drag.y.round() as i32);
                }
                if steps != 0 {
                    let anchor = hover.map(|p| p - avail.center()).unwrap_or(Vec2::ZERO);
                    view.zoom_anchored(
                        steps.clamp(-4, 4),
                        anchor.x.round() as i32,
                        anchor.y.round() as i32,
                    );
                }
                let (iw, ih) = view.dimensions();
                let fit = (avail.width() / iw.max(1) as f32).min(avail.height() / ih.max(1) as f32);
                let scale = if view.actual_pixels {
                    1.0
                } else {
                    fit * 2f32.powf(f32::from(view.zoom) / 2.0)
                };
                view.clamp_centre_pan(
                    avail.width() as i32,
                    avail.height() as i32,
                    (iw as f32 * scale) as i32,
                    (ih as f32 * scale) as i32,
                    48,
                );
            }
        }
        // Phase 1 (borrowed): metadata + a downscaled copy on cache miss.
        let mut fresh: Option<egui::ColorImage> = None;
        let meta = {
            let Some(editor) = self.app.editor() else {
                return;
            };
            let Some(crate::document::Preview::Image(view)) = &editor.doc.preview else {
                return;
            };
            let (w, h) = view.dimensions();
            let path = editor.doc.path.clone().unwrap_or_default();
            let hit = matches!(&self.image_tex, Some((p, tw, th, _)) if *p == path && *tw == w && *th == h);
            if !hit && w > 0 && h > 0 {
                let cap = 2048u32;
                let down = (w.max(h) as f32 / cap as f32).max(1.0);
                let tw = ((w as f32 / down).round() as u32).clamp(1, cap);
                let th = ((h as f32 / down).round() as u32).clamp(1, cap);
                let raw = view.pixels.as_raw();
                let mut bytes = Vec::with_capacity((tw * th * 4) as usize);
                for y in 0..th {
                    let sy = (u64::from(y) * u64::from(h) / u64::from(th)) as u32;
                    for x in 0..tw {
                        let sx = (u64::from(x) * u64::from(w) / u64::from(tw)) as u32;
                        let i = ((sy * w + sx) * 4) as usize;
                        match raw.get(i..i + 4) {
                            Some(px) => bytes.extend_from_slice(px),
                            None => bytes.extend_from_slice(&[0, 0, 0, 0]),
                        }
                    }
                }
                fresh = Some(egui::ColorImage::from_rgba_unmultiplied(
                    [tw as usize, th as usize],
                    &bytes,
                ));
            }
            (
                path,
                editor.doc.name(),
                view.format.clone(),
                w,
                h,
                view.zoom,
                view.actual_pixels,
                view.pan_x,
                view.pan_y,
            )
        };
        let (path, name, format, w, h, zoom, actual, pan_x, pan_y) = meta;
        if let Some(image) = fresh {
            let handle = ui.ctx().load_texture(
                format!("preview:{}", path.display()),
                image,
                egui::TextureOptions::LINEAR,
            );
            self.image_tex = Some((path, w, h, handle));
        }
        let Some((_, _, _, handle)) = &self.image_tex else {
            return;
        };
        let tex_id = handle.id();
        let painter = ui.painter_at(rect);
        let caption_h = 30.0;
        let avail = Rect::from_min_max(
            rect.min + Vec2::new(16.0, 16.0),
            Pos2::new(rect.right() - 16.0, rect.bottom() - caption_h),
        );
        if avail.width() > 4.0 && avail.height() > 4.0 && w > 0 && h > 0 {
            let fit = (avail.width() / w as f32).min(avail.height() / h as f32);
            let scale = if actual {
                1.0
            } else {
                fit * 2f32.powf(f32::from(zoom) / 2.0)
            };
            let size = Vec2::new(w as f32 * scale, h as f32 * scale);
            let centre = avail.center() + Vec2::new(pan_x as f32, pan_y as f32);
            let img_rect = Rect::from_center_size(centre, size);
            painter.rect_filled(img_rect, 0.0, col(pal.sidebar_bg));
            // UE-232 checkerboard under transparency.
            for (cx, cy, cw, ch, light) in crate::image_view::checkerboard_cells(
                img_rect.left() as i64,
                img_rect.top() as i64,
                img_rect.width() as i64,
                img_rect.height() as i64,
                12,
            ) {
                painter.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(cx as f32, cy as f32),
                        Vec2::new(cw as f32, ch as f32),
                    ),
                    0.0,
                    if light {
                        col(pal.popup_bg)
                    } else {
                        col(pal.sidebar_bg)
                    },
                );
            }
            painter.image(
                tex_id,
                img_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            painter.rect_stroke(
                img_rect,
                0.0,
                Stroke::new(1.0_f32, col(pal.border)),
                egui::StrokeKind::Outside,
            );
            let pct = (scale * 100.0).round() as i64;
            painter.text(
                Pos2::new(rect.center().x, rect.bottom() - caption_h / 2.0),
                Align2::CENTER_CENTER,
                format!(
                    "{name} · {w}×{h} · {format} · {pct}% · drag pan · wheel zoom · double-click fit/actual · +/− zoom · 0 fit · 1 actual size"
                ),
                FontId::proportional(12.5),
                col(pal.sidebar_dim),
            );
        }
    }

    /// UE-233: archive entry list (name + size) instead of the raw
    /// summary text; only the visible rows are painted and the wheel
    /// scroll (scroll_top) walks the entry list.
    fn paint_archive_preview(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Palette, line_h: f32) {
        let painter = ui.painter_at(rect);
        let header_h = line_h * 2.4;
        let footer_h = line_h;
        let visible = (((rect.height() - header_h - footer_h) / line_h) as usize).max(1);
        let mut clamped_top = self.scroll_top;
        {
            let Some(editor) = self.app.editor() else {
                return;
            };
            let Some(crate::document::Preview::Archive(index)) = &editor.doc.preview else {
                return;
            };
            let entries = &index.entries;
            let total: u64 = entries.iter().fold(0u64, |n, e| n.saturating_add(e.size));
            painter.text(
                Pos2::new(rect.left() + 16.0, rect.top() + 8.0),
                Align2::LEFT_TOP,
                editor.doc.name(),
                FontId::proportional(16.0),
                col(pal.accent),
            );
            painter.text(
                Pos2::new(rect.left() + 16.0, rect.top() + 8.0 + line_h * 1.1),
                Align2::LEFT_TOP,
                format!(
                    "{} entries · {} expanded · expand the ZIP in Explorer to open a member",
                    entries.len(),
                    crate::archive::byte_label(total)
                ),
                FontId::proportional(12.5),
                col(pal.sidebar_dim),
            );
            painter.line_segment(
                [
                    Pos2::new(rect.left() + 16.0, rect.top() + header_h - 4.0),
                    Pos2::new(rect.right() - 16.0, rect.top() + header_h - 4.0),
                ],
                Stroke::new(1.0_f32, col(pal.border)),
            );
            clamped_top = self.scroll_top.min(entries.len().saturating_sub(visible));
            let name_clip = Rect::from_min_max(
                Pos2::new(rect.left() + 16.0, rect.top() + header_h),
                Pos2::new(rect.right() - 150.0, rect.bottom() - footer_h),
            );
            let name_painter = painter.with_clip_rect(name_clip);
            for (i, entry) in entries.iter().skip(clamped_top).take(visible).enumerate() {
                let y = rect.top() + header_h + i as f32 * line_h;
                if i % 2 == 1 {
                    painter.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(rect.left() + 8.0, y),
                            Vec2::new(rect.width() - 16.0, line_h),
                        ),
                        3.0,
                        col(pal.line_highlight),
                    );
                }
                let label = format!(
                    "{}{}{}",
                    entry.name,
                    if entry.directory { "/" } else { "" },
                    if entry.symlink { "  [link]" } else { "" }
                );
                name_painter.text(
                    Pos2::new(rect.left() + 16.0, y + 1.0),
                    Align2::LEFT_TOP,
                    label,
                    FontId::monospace(13.0),
                    if entry.directory {
                        col(pal.accent)
                    } else {
                        col(pal.fg)
                    },
                );
                painter.text(
                    Pos2::new(rect.right() - 16.0, y + 1.0),
                    Align2::RIGHT_TOP,
                    crate::archive::byte_label(entry.size),
                    FontId::monospace(13.0),
                    col(pal.sidebar_dim),
                );
            }
            let shown_end = (clamped_top + visible).min(entries.len());
            painter.text(
                Pos2::new(rect.right() - 16.0, rect.bottom() - footer_h + 2.0),
                Align2::RIGHT_TOP,
                format!(
                    "{}–{} of {}",
                    clamped_top + usize::from(!entries.is_empty()),
                    shown_end,
                    entries.len()
                ),
                FontId::proportional(12.0),
                col(pal.sidebar_dim),
            );
        }
        self.scroll_top = clamped_top;
    }

    pub(super) fn editor_surface(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        if view.tabs.is_empty() {
            self.editor_rect = ui.available_rect_before_wrap();
            self.welcome(ui, view);
            return;
        }
        let pal = self.app.theme.palette.clone();
        let font_size = (self.font_size * view.zoom).clamp(8.0, 40.0);
        let line_h = font_size * 1.35;
        let font = FontId::monospace(font_size);
        let char_w = ui
            .painter()
            .layout_no_wrap("M".to_owned(), font.clone(), col(pal.fg))
            .size()
            .x
            .max(1.0);
        let avail = ui.available_size();
        let (full_rect, resp) = ui.allocate_exact_size(avail, Sense::click_and_drag());
        // UE-331: split painting from the snapshot. Each pane paints
        // in its normalized rect inside the editor area; the active
        // pane gets the full editor surface below, inactive panes
        // paint title + snapshot lines/spans, click focuses the pane
        // (same focus mechanism as the old right-stack preview, which
        // this replaces). Dragging the active pane's inner edge
        // resizes it.
        let mut rect = full_rect;
        let mut pane_click = false;
        if view.splits.len() > 1 {
            let pane_rect = |norm: (f32, f32, f32, f32)| {
                Rect::from_min_size(
                    Pos2::new(
                        full_rect.left() + norm.0.clamp(0.0, 1.0) * full_rect.width(),
                        full_rect.top() + norm.1.clamp(0.0, 1.0) * full_rect.height(),
                    ),
                    Vec2::new(
                        norm.2.clamp(0.0, 1.0) * full_rect.width(),
                        norm.3.clamp(0.0, 1.0) * full_rect.height(),
                    ),
                )
                .intersect(full_rect)
            };
            for pane in &view.splits {
                if pane.active {
                    rect = pane_rect(pane.rect);
                }
            }
            if resp.dragged()
                && let Some(pos) = resp.interact_pointer_pos()
            {
                if rect.right() < full_rect.right() - 2.0 && (pos.x - rect.right()).abs() < 8.0 {
                    self.app
                        .split_layout
                        .resize_active(resp.drag_delta().x / full_rect.width().max(1.0));
                    pane_click = true;
                } else if rect.bottom() < full_rect.bottom() - 2.0
                    && (pos.y - rect.bottom()).abs() < 8.0
                {
                    self.app
                        .split_layout
                        .resize_active(resp.drag_delta().y / full_rect.height().max(1.0));
                    pane_click = true;
                }
            }
            let painter = ui.painter_at(full_rect);
            for pane in &view.splits {
                let pr = pane_rect(pane.rect);
                if pr.width() < 40.0 || pr.height() < line_h {
                    continue;
                }
                painter.rect_stroke(
                    pr,
                    0.0,
                    Stroke::new(
                        1.0_f32,
                        if pane.active {
                            col(pal.accent)
                        } else {
                            col(pal.border)
                        },
                    ),
                    egui::StrokeKind::Inside,
                );
                if pane.active {
                    continue;
                }
                if resp.clicked()
                    && let Some(pos) = resp.interact_pointer_pos()
                    && pr.contains(pos)
                {
                    pane_click = true;
                    let cur = self.app.split_layout.active_group;
                    let active_idx = self.app.active;
                    self.app.split_group_editors.retain(|(g, _)| *g != cur);
                    self.app.split_group_editors.push((cur, active_idx));
                    if self.app.split_layout.focus_group(pane.group)
                        && let Some((_, idx)) = self
                            .app
                            .split_group_editors
                            .iter()
                            .find(|(g, _)| *g == pane.group)
                            .copied()
                        && idx < self.app.editors.len()
                    {
                        self.app.active = idx;
                    }
                }
                let pane_painter = painter.with_clip_rect(pr);
                pane_painter.rect_filled(pr, 0.0, col(pal.bg));
                pane_painter.rect_filled(
                    Rect::from_min_size(pr.min, Vec2::new(pr.width(), line_h)),
                    0.0,
                    col(pal.tab_inactive_bg),
                );
                let title: &str = &pane.title;
                pane_painter.text(
                    Pos2::new(pr.left() + 8.0, pr.top() + 2.0),
                    Align2::LEFT_TOP,
                    format!("{title} #{}", pane.group),
                    FontId::proportional(12.0),
                    col(pal.tab_inactive_fg),
                );
                let gutter_w = 48.0;
                let rows = ((pr.height() - line_h) / line_h).max(0.0) as usize;
                for (row, line) in pane.lines.iter().take(rows).enumerate() {
                    let y = pr.top() + line_h + row as f32 * line_h;
                    if line.is_cursor_line {
                        pane_painter.rect_filled(
                            Rect::from_min_size(
                                Pos2::new(pr.left(), y),
                                Vec2::new(pr.width(), line_h),
                            ),
                            0.0,
                            col(pal.line_highlight),
                        );
                    }
                    if let Some(color) = coverage_color(&pal, line.coverage) {
                        pane_painter.rect_filled(
                            Rect::from_min_size(
                                Pos2::new(pr.left() + gutter_w - 5.0, y + 2.0),
                                Vec2::new(3.0, line_h - 4.0),
                            ),
                            1.0,
                            color,
                        );
                    }
                    pane_painter.text(
                        Pos2::new(pr.left() + gutter_w - 10.0, y + 1.0),
                        Align2::RIGHT_TOP,
                        format!("{}", line.number + 1),
                        font.clone(),
                        col(pal.gutter_fg),
                    );
                    // Expand tabs to stops, remembering each char's
                    // display column so spans land on the painted text.
                    let chars: Vec<char> = line.text.chars().collect();
                    let mut dc_of = vec![0usize; chars.len() + 1];
                    let mut display = String::new();
                    let mut dc = 0usize;
                    for (i, c) in chars.iter().enumerate() {
                        dc_of[i] = dc;
                        if *c == '\t' {
                            let n = 4 - (dc % 4);
                            display.extend(std::iter::repeat_n(' ', n));
                            dc += n;
                        } else {
                            display.push(*c);
                            dc += 1;
                        }
                    }
                    dc_of[chars.len()] = dc;
                    let text_x = pr.left() + gutter_w;
                    pane_painter.text(
                        Pos2::new(text_x, y + 1.0),
                        Align2::LEFT_TOP,
                        &display,
                        font.clone(),
                        col(pal.fg),
                    );
                    for span in &line.spans {
                        let start = span.start.min(chars.len());
                        let end = span.end.min(chars.len());
                        if start >= end {
                            continue;
                        }
                        let seg: String = display
                            .chars()
                            .skip(dc_of[start])
                            .take(dc_of[end] - dc_of[start])
                            .collect();
                        paint_styled(
                            &pane_painter,
                            Pos2::new(text_x + dc_of[start] as f32 * char_w, y + 1.0),
                            &seg,
                            font.clone(),
                            col(span.fg),
                            span.bold,
                            span.italic,
                            span.underline,
                        );
                    }
                }
            }
        }
        self.editor_rect = rect;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, col(pal.bg));
        // UE-230: editor right-click menu (attached before every early
        // return so the popup persists across frames).
        self.editor_context_menu(&resp, &pal);

        let rows = ((rect.height() / line_h) as usize).max(1);
        // Round 41 decipher live state (shared with TUI via core):
        // settings from .termed/decipher-settings.json, buffer
        // identity for fold/focus/silhouette caches.
        let decipher_root = view.root.clone();
        let decipher_settings = crate::core::ai_decipher_r41::settings(&decipher_root);
        let (decipher_key, decipher_version, decipher_path) = match self.app.editor() {
            Some(e) => (
                e.doc
                    .path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "untitled".to_string()),
                e.doc.version,
                e.doc.path.clone(),
            ),
            None => ("untitled".to_string(), 0, None),
        };
        let decipher_cursor_moved =
            crate::core::ai_decipher_r41::note_cursor_changed(&decipher_key, view.cursor.0);
        // Tab switch: restore that editor's scroll (palette/keyboard opens too).
        if view.active_tab != self.last_active_tab {
            self.last_active_tab = view.active_tab;
            self.scroll_top = self.app.editor().map(|e| e.scroll_line).unwrap_or(0);
            self.scroll_col = 0;
            self.last_cursor = view.cursor;
            // Place-by-meaning anchor: auto-restore once per file
            // per session on (re)open, relocating by meaning even
            // if the file was edited since the anchor was saved.
            if let Some(path) = &decipher_path {
                let rel = crate::search::relative(&decipher_root, path);
                if crate::core::ai_decipher_r41::anchor_restore_pending(&rel) {
                    let text: String = self
                        .app
                        .editor()
                        .map(|e| e.doc.rope.to_string().chars().take(2_000_000).collect())
                        .unwrap_or_default();
                    if let Some(restored) = crate::core::ai_decipher_r41::auto_restore_place_anchor(
                        &decipher_root,
                        &rel,
                        &text,
                        &decipher_settings,
                    ) {
                        self.scroll_top = restored.line;
                        if let Some(e) = self.app.editor_mut() {
                            e.goto_line(restored.line);
                        }
                        self.last_cursor =
                            self.app.editor().map(|e| e.cursor()).unwrap_or(view.cursor);
                    }
                }
            }
        }
        // UE-232/233: image/archive previews paint instead of text.
        if self.paint_preview(ui, rect, &pal, line_h, &resp) {
            self.caret_rect = Rect::NOTHING;
            return;
        }
        // UE-238 go-to/search fold snap: a jump (go-to-line, search
        // hit, definition, anchor restore) must never leave the
        // caret on a fold-hidden line — it snaps to the hiding
        // header, visible and one toggle from the target. Runs
        // every frame on the live fold state, so every jump path
        // is covered without each call site remembering to snap;
        // the fold itself stays folded. `view` is this frame's
        // snapshot, so on a snap we also pin last_cursor/scroll to
        // the header instead of letting cursor-follow chase the
        // hidden line.
        {
            let snap = self.app.editor().and_then(|e| {
                let path = e.doc.path.as_ref()?;
                let (_, state) = self.app.folds.iter().find(|(p, _)| p == path)?;
                if state.is_empty() {
                    return None;
                }
                let lines: Vec<String> =
                    (0..e.doc.len_lines()).map(|l| e.doc.line_str(l)).collect();
                let ranges = crate::core::folding::fold_ranges(&lines);
                let (line, col) = e.cursor();
                let snapped = state.snap_to_visible(line, &ranges);
                (snapped != line).then_some((snapped, col))
            });
            if let Some((snapped, col)) = snap {
                if let Some(e) = self.app.editor_mut() {
                    e.move_to(snapped, col, false);
                }
                self.last_cursor = view.cursor;
                if snapped < self.scroll_top || snapped >= self.scroll_top + rows {
                    self.scroll_top = snapped.saturating_sub(rows / 3);
                    self.scroll_seg = 0;
                }
            }
        }
        // UE-231: soft wrap paints visual rows; horizontal scroll is
        // meaningless while wrapping, so it is ignored (not cleared).
        let wrap = self.app.word_wrap();
        let scroll_x_cols = if wrap { 0 } else { self.scroll_col };
        // UE-238: sticky-scroll scope rows pinned above the body. Sync
        // the editor's scroll first so the scope matches this frame.
        if let Some(editor) = self.app.editors.get_mut(self.app.active) {
            editor.scroll_line = self.scroll_top;
        }
        let sticky = self.app.sticky_scroll_lines();
        let sticky_rows = sticky.len().min(8).min(rows.saturating_sub(2));
        let sticky_h = sticky_rows as f32 * line_h;
        let body_rows = (rows - sticky_rows).max(1);
        if view.cursor != self.last_cursor {
            self.last_cursor = view.cursor;
            if wrap {
                // UE-231 segment-aware follow: row counts collected
                // first (bounded window around scroll/cursor), then
                // the shared session helper picks (top, seg).
                let width_cols = (((rect.width() - 90.0) / char_w) as usize).max(4);
                let tab_w = self.app.editor().map(|e| e.doc.tab_width).unwrap_or(4);
                let lo = self.scroll_top.min(view.cursor.0);
                let hi = self.scroll_top.max(view.cursor.0);
                let counts: std::collections::HashMap<usize, usize> = if hi - lo
                    <= body_rows * 4 + 64
                {
                    match self.app.editor() {
                        Some(e) => (lo..=hi)
                            .map(|l| {
                                (
                                    l,
                                    crate::editor::wrap_line(&e.doc.line_str(l), width_cols, tab_w)
                                        .len()
                                        .max(1),
                                )
                            })
                            .collect(),
                        None => Default::default(),
                    }
                } else {
                    Default::default()
                };
                let cursor_seg = self
                    .app
                    .editor()
                    .map(|e| {
                        crate::editor::wrap_line(&e.doc.line_str(view.cursor.0), width_cols, tab_w)
                            .iter()
                            .rposition(|s| s.start <= view.cursor.1)
                            .unwrap_or(0)
                    })
                    .unwrap_or(0);
                if counts.is_empty() {
                    self.scroll_top = view.cursor.0;
                    self.scroll_seg = 0;
                } else {
                    let (top, seg) = crate::core::session::visual_scroll_follow_seg(
                        self.scroll_top,
                        self.scroll_seg,
                        view.cursor.0,
                        cursor_seg,
                        body_rows,
                        |l| counts.get(&l).copied().unwrap_or(1),
                    );
                    self.scroll_top = top;
                    self.scroll_seg = seg;
                }
            } else if view.cursor.0 < self.scroll_top {
                self.scroll_top = view.cursor.0;
                self.scroll_seg = 0;
            } else if view.cursor.0 >= self.scroll_top + body_rows {
                self.scroll_top = view.cursor.0 + 1 - body_rows;
                self.scroll_seg = 0;
            }
            if !wrap {
                // Horizontal follow: keep the caret on screen.
                let gutter = if view.line_numbers { 56.0 } else { 12.0 };
                let visible_cols = ((rect.width() - gutter - 90.0) / char_w).max(10.0) as usize;
                if view.cursor.1 < self.scroll_col {
                    self.scroll_col = view.cursor.1;
                } else if view.cursor.1 >= self.scroll_col + visible_cols {
                    self.scroll_col = view.cursor.1 + 1 - visible_cols;
                }
            }
        }
        // Semantic scroll landing (round 41): tick a running fling
        // (overshoot-settle curve from core), or convert a large
        // wheel jump with an unmoved cursor into a landing
        // animation toward the nearest sequence boundary. Dragging
        // or cursor movement cancels/never hijacks.
        if resp.dragged() {
            crate::core::ai_decipher_r41::cancel_scroll_animation();
            crate::core::ai_decipher_r41::note_animation_scroll(&decipher_key, self.scroll_top);
        } else if let Some(offset) = crate::core::ai_decipher_r41::tick_scroll_animation() {
            self.scroll_top = offset.round().max(0.0) as usize;
            crate::core::ai_decipher_r41::note_animation_scroll(&decipher_key, self.scroll_top);
            ui.ctx().request_repaint();
        } else if !decipher_cursor_moved
            && crate::core::ai_decipher_r41::painted_scroll_jump(&decipher_key, self.scroll_top)
                .is_some_and(|jump| jump.abs() >= (body_rows as i64).max(12))
        {
            let text: String = self
                .app
                .editor()
                .map(|e| e.doc.rope.to_string().chars().take(2_000_000).collect())
                .unwrap_or_default();
            if let Some(start) = crate::core::ai_decipher_r41::note_painted_scroll(
                &decipher_key,
                self.scroll_top,
                body_rows,
                &text,
                &decipher_settings,
            ) {
                self.scroll_top = start;
                ui.ctx().request_repaint();
            }
        } else {
            crate::core::ai_decipher_r41::note_animation_scroll(&decipher_key, self.scroll_top);
        }
        let max_top = view.line_count.saturating_sub(1);
        self.scroll_top = self.scroll_top.min(max_top);
        if let Some(editor) = self.app.editors.get_mut(self.app.active) {
            editor.scroll_line = self.scroll_top;
            editor.view_height = body_rows;
        }
        // Duplicate-meaning collapse (round 41): collapsed repeat
        // windows hide behind their badge row. Stale-version folds
        // hide nothing (core gate), so edits are never swallowed.
        let dup_hidden =
            crate::core::ai_decipher_r41::duplicate_hidden_lines(&decipher_key, decipher_version);
        // Round 42: structure folds (op 2) hide in paint too.
        let structure_hidden = crate::core::ai_decipher_ops_r41::structure_hidden_lines(
            &decipher_key,
            decipher_version,
        );
        let lines = session::visible_lines(
            &mut self.app,
            self.scroll_top,
            body_rows + dup_hidden.len() + structure_hidden.len(),
        );
        let lines: Vec<_> = lines
            .into_iter()
            .filter(|l| !dup_hidden.contains(&l.number) && !structure_hidden.contains(&l.number))
            .collect();
        // Focus tunnel (round 41): per-line opacity, cached in core
        // per (file, version, cursor window); text cloned only on
        // a cache miss while the tunnel is on.
        let focus_opacity: Option<Vec<f32>> =
            match crate::core::ai_decipher_r41::focus_opacities_cached(
                &decipher_key,
                decipher_version,
                view.cursor.0,
                &decipher_settings,
            ) {
                Some(cached) => Some(cached),
                None if crate::core::ai_decipher_r41::focus_tunnel_active() => {
                    let text: String = self
                        .app
                        .editor()
                        .map(|e| e.doc.rope.to_string().chars().take(2_000_000).collect())
                        .unwrap_or_default();
                    crate::core::ai_decipher_r41::focus_opacities(
                        &decipher_key,
                        decipher_version,
                        &text,
                        view.cursor.0,
                        &decipher_settings,
                    )
                }
                None => None,
            };
        // Silhouette streaming preview (round 41): scheduler
        // advances one sharpening batch per frame, viewport-first;
        // unresolved rows paint skeleton bars (never blank).
        let silhouette_lines: std::collections::HashMap<
            usize,
            crate::core::ai_decipher_r41::SilhouetteFrameLine,
        > = if decipher_settings.enabled && decipher_settings.silhouette_preview {
            let text: String = if crate::core::ai_decipher_r41::silhouette_needs_text(
                &decipher_key,
                decipher_version,
            ) {
                self.app
                    .editor()
                    .map(|e| e.doc.rope.to_string().chars().take(2_000_000).collect())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let frame = crate::core::ai_decipher_r41::silhouette_frame(
                &decipher_key,
                decipher_version,
                &text,
                self.scroll_top,
                self.scroll_top,
                body_rows + dup_hidden.len(),
                2,
                &decipher_settings,
            );
            if crate::core::ai_decipher_r41::silhouette_sharpening() {
                ui.ctx().request_repaint();
            }
            frame
                .map(|(lines, _fraction)| lines.into_iter().map(|l| (l.line, l)).collect())
                .unwrap_or_default()
        } else {
            std::collections::HashMap::new()
        };
        let digits = format!("{}", view.line_count.max(1)).len();
        let gutter_w = if view.line_numbers {
            digits as f32 * char_w + 20.0
        } else {
            12.0
        };
        let minimap_w = if view.minimap { 72.0 } else { 0.0 };
        let text_x = rect.left() + gutter_w;
        painter.line_segment(
            [
                Pos2::new(rect.left() + gutter_w - 8.0, rect.top()),
                Pos2::new(rect.left() + gutter_w - 8.0, rect.bottom()),
            ],
            Stroke::new(1.0_f32, col(pal.border)),
        );

        let tab_width = self.app.editor().map(|e| e.doc.tab_width).unwrap_or(4);
        // Display-column mapping: a tab advances to the next tab stop, so
        // caret/selection/spans/diagnostics align with the painted text.
        let display_col = |text: &str, char_col: usize| -> usize {
            let mut dc = 0usize;
            for (i, c) in text.chars().enumerate() {
                if i >= char_col {
                    break;
                }
                if c == '\t' {
                    dc += tab_width.max(1) - (dc % tab_width.max(1));
                } else {
                    dc += 1;
                }
            }
            dc
        };
        // UE-231: expand the visible lines into visual rows. Wrap off
        // is one whole-line segment per line (end = MAX so every
        // decoration range passes through unclipped, exactly as
        // before); wrap on uses the shared wrap_line segments, each
        // consuming one line_h below the sticky band (UE-238).
        let width_cols = (((rect.right() - minimap_w - 10.0 - text_x) / char_w) as usize).max(4);
        // (index into lines, segment, is first row of line, is last)
        let mut visual: Vec<(usize, crate::editor::Seg, bool, bool)> = Vec::new();
        for (line_idx, line) in lines.iter().enumerate() {
            if visual.len() >= body_rows {
                break;
            }
            let segs = if wrap {
                crate::editor::wrap_line(&line.text, width_cols, tab_width)
            } else {
                vec![crate::editor::Seg {
                    start: 0,
                    end: usize::MAX,
                    dstart: 0,
                    indent: 0,
                }]
            };
            let seg_count = segs.len();
            // UE-231: first painted line starts at scroll_seg.
            let skip = if line.number == self.scroll_top {
                self.scroll_seg.min(seg_count.saturating_sub(1))
            } else {
                0
            };
            for (k, seg) in segs.into_iter().enumerate().skip(skip) {
                if visual.len() >= body_rows {
                    break;
                }
                visual.push((line_idx, seg, k == 0, k + 1 == seg_count));
            }
        }
        for (row_idx, &(line_idx, seg, first_seg, _last_seg)) in visual.iter().enumerate() {
            let line = &lines[line_idx];
            let seg_end = seg.end.min(line.text.chars().count());
            let y = rect.top() + sticky_h + row_idx as f32 * line_h;
            // Focus tunnel opacity for this line (1 = full contrast).
            let row_opacity = focus_opacity
                .as_ref()
                .and_then(|o| o.get(line.number).copied())
                .unwrap_or(1.0);
            let dim = |c: ratatui::style::Color| {
                if row_opacity >= 0.999 {
                    col(c)
                } else {
                    col(crate::theme::mix(pal.bg, c, row_opacity))
                }
            };
            // Display column -> x on this visual row: continuation rows
            // shift by their indent and drop the columns already shown.
            let x_of = |dc: usize| {
                text_x
                    + (seg.indent as i64 + dc as i64 - seg.dstart as i64 - scroll_x_cols as i64)
                        as f32
                        * char_w
            };
            if line.is_cursor_line && view.cursor_line_highlight {
                painter.rect_filled(
                    Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), line_h)),
                    0.0,
                    col(pal.line_highlight),
                );
            }
            if let Some(((sl, sc), (el, ec))) = view.selection {
                if line.number >= sl && line.number <= el {
                    let from = if line.number == sl { sc } else { 0 };
                    let to = if line.number == el {
                        ec
                    } else {
                        line.text.chars().count()
                    };
                    // Clip to this visual row's segment (UE-231).
                    let from = from.max(seg.start);
                    let to = to.min(seg.end);
                    if from <= to {
                        let x0 = x_of(display_col(&line.text, from));
                        let x1 = x_of(display_col(&line.text, to));
                        painter.rect_filled(
                            Rect::from_min_size(
                                Pos2::new(x0, y),
                                Vec2::new((x1 - x0).max(2.0), line_h),
                            ),
                            0.0,
                            col(pal.selection),
                        );
                    }
                }
            }
            if view.find.visible {
                if let Some(editor) = self.app.editor() {
                    for (i, (start, end)) in self.app.find.matches.iter().enumerate() {
                        let (ml, mc) = editor.doc.pos(*start);
                        if ml != line.number {
                            continue;
                        }
                        let (_, ec) = editor.doc.pos(*end);
                        let bg = if view.find.current == Some(i) {
                            col(pal.find_match_current)
                        } else {
                            col(pal.find_match)
                        };
                        // Clip to this visual row's segment (UE-231);
                        // wrap-off keeps the original painting.
                        let from = mc.max(seg.start);
                        let to = ec.min(seg.end);
                        if from <= to || !wrap {
                            let x0 = x_of(display_col(&line.text, from));
                            let x1 = x_of(display_col(&line.text, to));
                            painter.rect_filled(
                                Rect::from_min_size(
                                    Pos2::new(x0, y),
                                    Vec2::new((x1 - x0).max(char_w), line_h),
                                ),
                                0.0,
                                bg,
                            );
                        }
                    }
                }
            }
            // UE-332: coverage gutter bar (covered/uncovered/partial)
            // from the snapshot, left of the text column.
            if first_seg && let Some(color) = coverage_color(&pal, line.coverage) {
                painter.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(text_x - 5.0, y + 2.0),
                        Vec2::new(3.0, line_h - 4.0),
                    ),
                    1.0,
                    color,
                );
            }
            // UE-238 fold chevron in the gutter.
            if first_seg && let Some(folded) = line.fold {
                painter.text(
                    Pos2::new(rect.left() + 2.0, y + line_h / 2.0),
                    Align2::LEFT_CENTER,
                    if folded { "\u{25b8}" } else { "\u{25be}" },
                    FontId::proportional(11.0),
                    col(pal.gutter_fg),
                );
            }
            if first_seg && line.bookmark {
                painter.circle_filled(
                    Pos2::new(rect.left() + 6.0, y + line_h / 2.0),
                    3.5,
                    col(pal.accent),
                );
            }
            // UE-297: breakpoint gutter dots + debug stopped marker.
            if first_seg {
                if let Some(editor) = self.app.editor() {
                    if let Some(path) = &editor.doc.path {
                        let rel = crate::search::relative(&self.app.explorer.root, path);
                        if self.app.breakpoints.get(&rel, line.number).is_some() {
                            painter.circle_filled(
                                Pos2::new(rect.left() + 6.0, y + line_h / 2.0),
                                4.5,
                                col(pal.error),
                            );
                        }
                        if let Some((stopped_path, stopped_line)) = &self.app.dap_stopped
                            && *stopped_line == line.number
                            && (stopped_path == &rel || stopped_path.ends_with(&rel))
                        {
                            painter.text(
                                Pos2::new(rect.left() + 2.0, y),
                                Align2::LEFT_TOP,
                                "▶",
                                FontId::proportional(11.0),
                                col(pal.warning),
                            );
                        }
                    }
                }
            }
            // UE-67: change markers vs the saved file, same colours and
            // meaning as the TUI gutter (added / modified / deleted-above).
            if first_seg && line.change > 0 {
                let color = match line.change {
                    1 => col(pal.diff_added),
                    2 => col(pal.diff_modified),
                    _ => col(pal.diff_deleted),
                };
                if line.change == 3 {
                    painter.rect_filled(
                        Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(10.0, 2.5)),
                        0.0,
                        color,
                    );
                } else {
                    painter.rect_filled(
                        Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(3.0, line_h)),
                        0.0,
                        color,
                    );
                }
            }
            if line.diag_severity > 0 {
                let color = if line.diag_severity == 1 {
                    col(pal.error)
                } else {
                    col(pal.warning)
                };
                // UE-78: the diagnostics gutter/underline preferences gate
                // desktop painting exactly as they gate the TUI.
                if first_seg && self.app.preferences.intellisense.diagnostics_gutter {
                    painter.text(
                        Pos2::new(rect.left() + gutter_w - 12.0, y + line_h / 2.0),
                        Align2::RIGHT_CENTER,
                        if line.diag_severity == 1 {
                            "✕"
                        } else {
                            "⚠"
                        },
                        FontId::proportional(11.0),
                        color,
                    );
                }
                for (start, end, sev) in &line.diag_ranges {
                    if !self.app.preferences.intellisense.diagnostics_underline {
                        break;
                    }
                    let start = (*start).max(seg.start);
                    let end = (*end).min(seg.end);
                    if start >= end && wrap {
                        continue;
                    }
                    let x0 = x_of(display_col(&line.text, start));
                    let x1 = x_of(display_col(&line.text, end));
                    let c = if *sev == 1 {
                        col(pal.error)
                    } else {
                        col(pal.warning)
                    };
                    painter.line_segment(
                        [
                            Pos2::new(x0, y + line_h - 2.0),
                            Pos2::new(x1.max(x0 + char_w), y + line_h - 2.0),
                        ],
                        Stroke::new(1.5_f32, c),
                    );
                }
            }
            if self.app.settings.indent_guides {
                let unit = tab_width.max(1);
                let lead = display_col(
                    &line.text,
                    line.text
                        .chars()
                        .take_while(|c| *c == ' ' || *c == '\t')
                        .count(),
                );
                let mut g = unit;
                while g < lead {
                    let x = text_x + (g as i64 - scroll_x_cols as i64) as f32 * char_w;
                    painter.line_segment(
                        [Pos2::new(x, y), Pos2::new(x, y + line_h)],
                        Stroke::new(1.0_f32, col(pal.indent_guide)),
                    );
                    g += unit;
                }
            }
            if first_seg && view.line_numbers {
                painter.text(
                    Pos2::new(rect.left() + gutter_w - 14.0, y + 1.0),
                    Align2::RIGHT_TOP,
                    format!(
                        "{}",
                        if view.relative_line_numbers && !line.is_cursor_line {
                            line.number.abs_diff(view.cursor.0)
                        } else {
                            line.number + 1
                        }
                    ),
                    font.clone(),
                    if line.is_cursor_line {
                        col(pal.gutter_fg_active)
                    } else {
                        col(pal.gutter_fg)
                    },
                );
            }
            // Duplicate-meaning badge on a collapsed fold's first
            // row: click it to cycle occurrences, gutter-click to
            // expand in place (handled in the click block below).
            if first_seg
                && let Some(badge) = crate::core::ai_decipher_r41::duplicate_badge(
                    &decipher_key,
                    decipher_version,
                    line.number,
                )
            {
                let badge_x = rect.right() - minimap_w - 12.0;
                let badge_w = (badge.chars().count() as f32 * char_w * 0.82)
                    .min((rect.right() - minimap_w - text_x - 8.0).max(0.0));
                painter.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(badge_x - badge_w, y + 1.0),
                        Vec2::new(badge_w, line_h - 2.0),
                    ),
                    3.0,
                    col(pal.popup_bg),
                );
                painter.text(
                    Pos2::new(badge_x - 4.0, y + 1.0),
                    Align2::RIGHT_TOP,
                    &badge,
                    FontId::proportional(11.0),
                    col(pal.accent),
                );
            }
            // Expand tabs to tab stops for display (this segment only;
            // tab stops stay relative to the whole line via dstart).
            let mut display = String::new();
            let mut dc = seg.dstart;
            for c in line.text.chars().skip(seg.start).take(seg_end - seg.start) {
                if c == '\t' {
                    let n = tab_width.max(1) - (dc % tab_width.max(1));
                    display.extend(std::iter::repeat_n(' ', n));
                    dc += n;
                } else {
                    display.push(c);
                    dc += 1;
                }
            }
            let clip = Rect::from_min_max(
                Pos2::new(text_x, rect.top()),
                Pos2::new(rect.right() - minimap_w, rect.bottom()),
            );
            let text_painter = painter.with_clip_rect(clip);
            text_painter.text(
                Pos2::new(x_of(seg.dstart), y + 1.0),
                Align2::LEFT_TOP,
                &display,
                font.clone(),
                dim(pal.fg),
            );
            // UE-332: spans paint bold/italic/underline as well as
            // colour; segment text is tab-expanded like the base line
            // so styled runs align with the painted grid.
            let chars: Vec<char> = line.text.chars().collect();
            for span in &line.spans {
                let start = span.start.max(seg.start).min(seg_end);
                let end = span.end.min(seg_end).max(seg.start);
                if start >= end {
                    continue;
                }
                let mut text = String::new();
                let mut dc = display_col(&line.text, start);
                for c in &chars[start..end] {
                    if *c == '\t' {
                        let n = tab_width.max(1) - (dc % tab_width.max(1));
                        text.extend(std::iter::repeat_n(' ', n));
                        dc += n;
                    } else {
                        text.push(*c);
                        dc += 1;
                    }
                }
                paint_styled(
                    &text_painter,
                    Pos2::new(x_of(display_col(&line.text, start)), y + 1.0),
                    &text,
                    font.clone(),
                    dim(span.fg),
                    span.bold,
                    span.italic,
                    span.underline,
                );
            }
            // Silhouette skeleton bar for not-yet-sharpened rows:
            // length/indent/cluster-colored shape instead of a
            // blank flash while streaming regions resolve.
            if first_seg
                && let Some(skel) = silhouette_lines.get(&line.number)
                && skel.state != crate::core::ai_decipher_r40::RegionState::Resolved
                && skel.length > 0
            {
                let (r, g, b) = crate::core::ai_decipher::cluster_color(skel.cluster);
                let bar_x = x_of(skel.indent);
                let bar_w = (skel.length as f32 * char_w)
                    .min((rect.right() - minimap_w - bar_x - 8.0).max(0.0));
                if bar_w > 0.0 {
                    painter.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(bar_x, y + line_h * 0.28),
                            Vec2::new(bar_w, line_h * 0.44),
                        ),
                        2.0,
                        Color32::from_rgba_unmultiplied(r, g, b, 150),
                    );
                }
            }
            // UE-29/30: bracket-pair highlight + bracket colorization,
            // parity with the TUI (session carries pair + per-line depths).
            if let Some(((l1, c1), (l2, c2))) = view.bracket_pair {
                for (bl, bc) in [(l1, c1), (l2, c2)] {
                    if bl == line.number && bc >= seg.start && bc < seg.end {
                        let x = x_of(display_col(&line.text, bc));
                        painter.rect_filled(
                            Rect::from_min_size(Pos2::new(x, y), Vec2::new(char_w, line_h)),
                            0.0,
                            col(pal.bracket_match),
                        );
                    }
                }
            }
            for (bcol, depth) in line
                .brackets
                .iter()
                .filter(|(bcol, _)| *bcol >= seg.start && *bcol < seg.end)
            {
                if let Some(ch) = line.text.chars().nth(*bcol) {
                    text_painter.text(
                        Pos2::new(x_of(display_col(&line.text, *bcol)), y + 1.0),
                        Align2::LEFT_TOP,
                        ch.to_string(),
                        font.clone(),
                        col(pal.brackets[depth % 3]),
                    );
                }
            }
            if self.app.settings.whitespace {
                for (ci, c) in line
                    .text
                    .chars()
                    .enumerate()
                    .skip(seg.start)
                    .take(seg_end - seg.start)
                {
                    if c == ' ' || c == '\t' {
                        painter.circle_filled(
                            Pos2::new(
                                x_of(display_col(&line.text, ci)) + char_w / 2.0,
                                y + line_h / 2.0,
                            ),
                            1.2,
                            col(pal.whitespace),
                        );
                    }
                }
            }
        }

        // UE-238: sticky-scroll rows pinned at the top of the editor
        // rect (distinct background, line numbers; click jumps, below).
        if sticky_rows > 0 {
            let hover = resp.hover_pos();
            for (i, (ln, text)) in sticky.iter().take(sticky_rows).enumerate() {
                let y = rect.top() + i as f32 * line_h;
                let row_rect = Rect::from_min_size(
                    Pos2::new(rect.left(), y),
                    Vec2::new(rect.width() - minimap_w, line_h),
                );
                let hovered = hover.is_some_and(|pos| row_rect.contains(pos));
                painter.rect_filled(
                    row_rect,
                    0.0,
                    if hovered {
                        col(pal.line_highlight)
                    } else {
                        col(pal.popup_bg)
                    },
                );
                if view.line_numbers {
                    painter.text(
                        Pos2::new(rect.left() + gutter_w - 14.0, y + 1.0),
                        Align2::RIGHT_TOP,
                        format!("{}", ln + 1),
                        font.clone(),
                        col(pal.gutter_fg),
                    );
                }
                let clip = Rect::from_min_max(
                    Pos2::new(text_x, y),
                    Pos2::new(rect.right() - minimap_w, y + line_h),
                );
                painter.with_clip_rect(clip).text(
                    Pos2::new(text_x, y + 1.0),
                    Align2::LEFT_TOP,
                    text.replace('\t', &" ".repeat(tab_width.max(1))),
                    font.clone(),
                    col(pal.fg),
                );
            }
            painter.line_segment(
                [
                    Pos2::new(rect.left(), rect.top() + sticky_h),
                    Pos2::new(rect.right() - minimap_w, rect.top() + sticky_h),
                ],
                Stroke::new(1.0_f32, col(pal.border)),
            );
        }

        // Caret (blinking unless reduced motion), editor focus only.
        // UE-231: the caret paints on the visual row whose segment
        // contains its column (last segment also owns end-of-line).
        self.caret_rect = Rect::NOTHING;
        if view.focus == Focus::Editor && view.palette.is_none() && view.dialog.is_none() {
            let (cl, cc) = view.cursor;
            let caret_row = visual
                .iter()
                .enumerate()
                .find(|(_, v)| lines[v.0].number == cl && cc >= v.1.start && (cc < v.1.end || v.3));
            if let Some((row_idx, vrow)) = caret_row {
                let line_text = self
                    .app
                    .editor()
                    .map(|e| e.doc.line_str(cl))
                    .unwrap_or_default();
                let x = text_x
                    + (vrow.1.indent as i64 + display_col(&line_text, cc) as i64
                        - vrow.1.dstart as i64
                        - scroll_x_cols as i64) as f32
                        * char_w;
                let y = rect.top() + sticky_h + row_idx as f32 * line_h;
                self.caret_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(2.0, line_h));
                let blink =
                    view.reduced_motion || (ui.ctx().input(|i| i.time) * 1.6) as i64 % 2 == 0;
                if blink {
                    painter.line_segment(
                        [Pos2::new(x, y + 2.0), Pos2::new(x, y + line_h - 2.0)],
                        Stroke::new(2.0_f32, col(pal.accent)),
                    );
                }
            }
        }

        // Minimap: line-density strip with viewport + click/drag to jump.
        if view.minimap && view.line_count > 0 {
            let mm = Rect::from_min_max(
                Pos2::new(rect.right() - minimap_w, rect.top()),
                rect.right_bottom(),
            );
            painter.rect_filled(mm, 0.0, col(pal.sidebar_bg));
            let scale = mm.height() / view.line_count as f32;
            // Ultra-graphics decipher minimap: bar length = line length,
            // x offset = indent, color = embedding cluster (data channel),
            // red tick = anomaly spike, accent tick = entropy boundary.
            if let Some(editor) = self.app.editor() {
                let version = editor.doc.version;
                if self.decipher_mm.as_ref().map(|(v, _)| *v) != Some(version) {
                    let text: String = editor
                        .doc
                        .rope
                        .to_string()
                        .chars()
                        .take(2_000_000)
                        .collect();
                    let (sil, _) = crate::core::ai_decipher::silhouette(&text, 0);
                    let emb = crate::core::ai_decipher::window_embeddings(&text, 16, None);
                    let scores = crate::core::ai_decipher::anomaly_scores(&emb);
                    let curve = crate::core::ai_decipher::entropy_curve(&text, 16);
                    let rows = sil
                        .iter()
                        .map(|l| {
                            (
                                l.length,
                                l.indent,
                                l.class,
                                l.cluster,
                                scores.get(l.line / 16).copied().unwrap_or(0.0),
                                curve.get(l.line / 16).map(|(_, _, c)| *c).unwrap_or(0.0),
                            )
                        })
                        .collect();
                    self.decipher_mm = Some((version, rows));
                }
            }
            if let Some((_, rows)) = &self.decipher_mm {
                let step = (view.line_count / 600).max(1);
                let mut l = 0usize;
                while l < view.line_count && l < rows.len() {
                    let (len, indent, _class, cluster, anomaly, boundary) = rows[l];
                    if len > 0 {
                        let y = mm.top() + l as f32 * scale;
                        let h = (scale * step as f32).max(1.0);
                        let (r, g, b) = crate::core::ai_decipher::cluster_color(cluster);
                        painter.rect_filled(
                            Rect::from_min_size(
                                Pos2::new(mm.left() + 4.0 + indent.min(24) as f32 * 0.5, y),
                                Vec2::new((len.min(90) as f32 * 0.7).max(1.0), h),
                            ),
                            0.0,
                            Color32::from_rgb(r, g, b),
                        );
                        if anomaly > 0.6 {
                            painter.rect_filled(
                                Rect::from_min_size(
                                    Pos2::new(mm.right() - 4.0, y),
                                    Vec2::new(3.0, h.max(2.0)),
                                ),
                                0.0,
                                Color32::from_rgb(255, 70, 60),
                            );
                        }
                        if boundary >= 0.35 {
                            painter.rect_filled(
                                Rect::from_min_size(
                                    Pos2::new(mm.left(), y),
                                    Vec2::new(3.0, h.max(2.0)),
                                ),
                                0.0,
                                col(pal.accent),
                            );
                        }
                    }
                    l += step;
                }
            }
            let vy = mm.top() + self.scroll_top as f32 * scale;
            let vh = (body_rows as f32 * scale).max(12.0);
            painter.rect_stroke(
                Rect::from_min_size(Pos2::new(mm.left(), vy), Vec2::new(minimap_w, vh)),
                0.0,
                Stroke::new(1.0_f32, col(pal.accent)),
                egui::StrokeKind::Inside,
            );
            if (resp.clicked() || resp.dragged())
                && let Some(pos) = resp.interact_pointer_pos()
                && mm.contains(pos)
            {
                let line =
                    (((pos.y - mm.top()) / scale) as usize).min(view.line_count.saturating_sub(1));
                self.scroll_top = line;
                return;
            }
        }

        // Scrollbar thumb (draggable) + overview marks.
        if view.line_count > body_rows {
            let track_h = rect.height();
            let thumb_h = (body_rows as f32 / view.line_count as f32 * track_h).max(24.0);
            let thumb_y = rect.top()
                + (self.scroll_top as f32 / view.line_count as f32) * (track_h - thumb_h);
            let sb_x = rect.right() - minimap_w - 8.0;
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(sb_x, thumb_y), Vec2::new(5.0, thumb_h)),
                2.0,
                col(pal.scrollbar_thumb),
            );
            if resp.dragged()
                && let Some(pos) = resp.interact_pointer_pos()
                && pos.x >= sb_x - 4.0
                && pos.x <= sb_x + 9.0
            {
                let frac = ((pos.y - rect.top()) / track_h).clamp(0.0, 1.0);
                let target = (frac * view.line_count.saturating_sub(1) as f32) as usize;
                // Smart-scrollbar snap, computed on drag only.
                let text: String = self
                    .app
                    .editor()
                    .map(|e| e.doc.rope.to_string().chars().take(500_000).collect())
                    .unwrap_or_default();
                self.scroll_top =
                    crate::core::ai_decipher_views_r41::build_scrollbar(&text).snap(target, 8);
                self.scroll_seg = 0;
                return;
            }
        }

        if !pane_click && (resp.clicked() || resp.dragged()) {
            if let Some(pos) = resp.interact_pointer_pos() {
                // UE-238: clicking a sticky row jumps scroll + caret to it.
                if sticky_rows > 0 && pos.y < rect.top() + sticky_h {
                    if resp.clicked() {
                        let i = ((pos.y - rect.top()) / line_h).max(0.0) as usize;
                        if let Some((ln, _)) = sticky.get(i) {
                            let ln = *ln;
                            self.scroll_top = ln;
                            input::click_to_cursor(&mut self.app, ln, 0, false);
                            self.last_cursor =
                                self.app.editor().map(|e| e.cursor()).unwrap_or((0, 0));
                        }
                    }
                    return;
                }
                // Duplicate badge gestures: gutter click expands
                // the fold in place; badge (right side) click
                // cycles to the next occurrence.
                let badge_row = ((pos.y - rect.top() - sticky_h) / line_h).max(0.0) as usize;
                if let Some(v) = visual.get(badge_row) {
                    let badge_line = lines[v.0].number;
                    if crate::core::ai_decipher_r41::duplicate_badge(
                        &decipher_key,
                        decipher_version,
                        badge_line,
                    )
                    .is_some()
                    {
                        if pos.x < text_x {
                            if resp.clicked() {
                                crate::core::ai_decipher_r41::expand_duplicate_fold_at(
                                    &decipher_key,
                                    decipher_version,
                                    badge_line,
                                );
                            }
                            return;
                        }
                        if resp.clicked() && pos.x > rect.right() - minimap_w - 340.0 {
                            if let Some(target) = crate::core::ai_decipher_r41::cycle_duplicate(
                                &decipher_key,
                                decipher_version,
                                badge_line,
                            ) {
                                self.scroll_top = target;
                                input::click_to_cursor(&mut self.app, target, 0, false);
                                self.last_cursor =
                                    self.app.editor().map(|e| e.cursor()).unwrap_or((0, 0));
                            }
                            return;
                        }
                    }
                }
                if pos.x < text_x {
                    return;
                }
                // UE-231: map the clicked visual row back through the
                // painted row table to (line, segment); below the last
                // painted row falls back to the plain line mapping.
                let row_idx = ((pos.y - rect.top() - sticky_h) / line_h).max(0.0) as usize;
                let (line, seg) = match visual.get(row_idx) {
                    Some(v) => (lines[v.0].number, v.1),
                    None => (
                        (self.scroll_top + row_idx).min(view.line_count.saturating_sub(1)),
                        crate::editor::Seg {
                            start: 0,
                            end: usize::MAX,
                            dstart: 0,
                            indent: 0,
                        },
                    ),
                };
                let disp_col = (((pos.x - text_x) / char_w).round() as i64 + scroll_x_cols as i64
                    - seg.indent as i64
                    + seg.dstart as i64)
                    .max(0) as usize;
                // Map display column back to a char column (tab stops).
                let line_text = self
                    .app
                    .editor()
                    .map(|e| e.doc.line_str(line))
                    .unwrap_or_default();
                let mut col_idx = line_text.chars().count();
                for ci in 0..=line_text.chars().count() {
                    if display_col(&line_text, ci) >= disp_col {
                        col_idx = ci;
                        break;
                    }
                }
                let col_idx = col_idx.clamp(seg.start, seg.end.min(line_text.chars().count()));
                let extend = ui.ctx().input(|i| i.modifiers.shift) || resp.dragged();
                if resp.double_clicked() {
                    input::double_click_word(&mut self.app, line, col_idx);
                } else {
                    input::click_to_cursor(&mut self.app, line, col_idx, extend);
                }
                self.last_cursor = self.app.editor().map(|e| e.cursor()).unwrap_or((0, 0));
            }
        }
    }
}
