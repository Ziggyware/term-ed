//! Foreground overlays: IntelliSense, palette, dialogs and toasts.

use super::*;

impl DesktopApp {
    pub(super) fn overlays(&mut self, ctx: &egui::Context, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        // IntelliSense: completion / hover / signature anchored at the caret.
        if view.palette.is_none() && self.caret_rect != Rect::NOTHING {
            let anchor = Pos2::new(self.caret_rect.left(), self.caret_rect.bottom() + 4.0);
            let completion_reveal = view.intelli.completion.as_ref().map(|c| c.selected)
                != self.last_completion_selected;
            self.last_completion_selected = view.intelli.completion.as_ref().map(|c| c.selected);
            if let Some(comp) = &view.intelli.completion {
                let mut chosen: Option<usize> = None;
                egui::Area::new(egui::Id::new("completion"))
                    .fixed_pos(anchor)
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(col(pal.popup_bg))
                            .stroke(Stroke::new(1.0_f32, col(pal.border)))
                            .corner_radius(6.0)
                            .inner_margin(6.0)
                            .show(ui, |ui| {
                                ui.set_max_width(520.0);
                                egui::ScrollArea::vertical()
                                    .max_height(260.0)
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        for (i, (label, detail)) in comp.items.iter().enumerate() {
                                            let text = if detail.is_empty() {
                                                label.clone()
                                            } else {
                                                format!("{label}   {detail}")
                                            };
                                            let resp = row(
                                                ui,
                                                &pal,
                                                i == comp.selected,
                                                false,
                                                true,
                                                completion_reveal,
                                                22.0,
                                                |painter, rect| {
                                                    painter.text(
                                                        Pos2::new(
                                                            rect.left() + 6.0,
                                                            rect.center().y,
                                                        ),
                                                        Align2::LEFT_CENTER,
                                                        &text,
                                                        FontId::monospace(12.5),
                                                        col(pal.popup_fg),
                                                    );
                                                },
                                            );
                                            if resp.clicked() {
                                                chosen = Some(i);
                                            }
                                        }
                                    });
                                if !comp.detail.is_empty() {
                                    ui.separator();
                                    ui.label(
                                        egui::RichText::new(&comp.detail)
                                            .color(col(pal.sidebar_dim))
                                            .size(12.0),
                                    );
                                }
                            });
                    });
                if let Some(i) = chosen {
                    if let Some(state) = &mut self.app.lsp.completion {
                        state.selected = i;
                    }
                    input::apply_key(&mut self.app, KeyInput::plain(Key::Enter));
                }
            } else if let Some(hover) = &view.intelli.hover {
                egui::Area::new(egui::Id::new("hover"))
                    .fixed_pos(anchor)
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(col(pal.popup_bg))
                            .stroke(Stroke::new(1.0_f32, col(pal.border)))
                            .corner_radius(6.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                ui.set_max_width(560.0);
                                ui.label(
                                    egui::RichText::new(hover)
                                        .color(col(pal.popup_fg))
                                        .size(12.5),
                                );
                            });
                    });
            }
            if let Some(sig) = &view.intelli.signature {
                egui::Area::new(egui::Id::new("signature"))
                    .fixed_pos(Pos2::new(
                        self.caret_rect.left(),
                        (self.caret_rect.top() - 34.0).max(0.0),
                    ))
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(col(pal.popup_bg))
                            .stroke(Stroke::new(1.0_f32, col(pal.border)))
                            .corner_radius(6.0)
                            .inner_margin(6.0)
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(sig)
                                        .color(col(pal.popup_fg))
                                        .font(FontId::monospace(12.5)),
                                );
                            });
                    });
            }
        }
        let palette_selected = view
            .palette
            .as_ref()
            .and_then(|p| p.items.iter().position(|i| i.selected));
        let palette_reveal = palette_selected != self.last_palette_selected;
        self.last_palette_selected = palette_selected;
        if let Some(palette) = &view.palette {
            let screen = ctx.content_rect();
            let mut dismiss = false;
            egui::Area::new(egui::Id::new("palette-dim"))
                .fixed_pos(screen.min)
                .order(egui::Order::Middle)
                .show(ctx, |ui| {
                    let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                    ui.painter()
                        .rect_filled(rect, 0.0, Color32::from_black_alpha(110));
                    if resp.clicked() {
                        dismiss = true;
                    }
                });
            if dismiss {
                input::apply_key(&mut self.app, KeyInput::plain(Key::Escape));
                return;
            }
            let mut chosen: Option<usize> = None;
            egui::Window::new(palette.title)
                .order(egui::Order::Foreground)
                .collapsible(false)
                .resizable(true)
                .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 60.0))
                .default_size(Vec2::new(680.0, 480.0))
                .frame(egui::Frame::new().fill(col(pal.popup_bg)))
                .show(ctx, |ui| {
                    // Input row with real caret position / placeholder.
                    let (display, dim) = if palette.input.is_empty() {
                        (palette.placeholder.to_owned(), true)
                    } else {
                        let chars: Vec<char> = palette.input.chars().collect();
                        let cursor = palette.cursor.min(chars.len());
                        let before: String = chars[..cursor].iter().collect();
                        let after: String = chars[cursor..].iter().collect();
                        (format!("› {before}▏{after}"), false)
                    };
                    let resp = row(ui, &pal, true, false, true, false, 30.0, |painter, rect| {
                        painter.text(
                            Pos2::new(rect.left() + 8.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            &display,
                            FontId::proportional(15.0),
                            if dim {
                                col(pal.sidebar_dim)
                            } else {
                                col(pal.fg)
                            },
                        );
                        painter.text(
                            Pos2::new(rect.right() - 8.0, rect.center().y),
                            Align2::RIGHT_CENTER,
                            format!("{}", palette.items.len()),
                            FontId::proportional(11.0),
                            col(pal.sidebar_dim),
                        );
                    });
                    let _ = resp;
                    ui.separator();
                    if palette.items.is_empty() {
                        ui.label(
                            egui::RichText::new("No matching results")
                                .color(col(pal.sidebar_dim))
                                .size(13.0),
                        );
                    }
                    egui::ScrollArea::vertical()
                        .max_height(360.0)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            for item in &palette.items {
                                let label = item.label.clone();
                                let hint = if palette.managed {
                                    String::new()
                                } else {
                                    item.hint.clone()
                                };
                                let matches = item.match_positions.clone();
                                let resp = row(
                                    ui,
                                    &pal,
                                    item.selected,
                                    false,
                                    true,
                                    palette_reveal,
                                    24.0,
                                    |painter, rect| {
                                        // Label with fuzzy-match highlighting.
                                        let font = FontId::proportional(13.0);
                                        let mut x = rect.left() + 8.0;
                                        let y = rect.center().y;
                                        let mut run = String::new();
                                        let mut run_match = false;
                                        let flush = |painter: &egui::Painter,
                                                     x: &mut f32,
                                                     run: &mut String,
                                                     matched: bool| {
                                            if run.is_empty() {
                                                return;
                                            }
                                            let galley = painter.layout_no_wrap(
                                                run.clone(),
                                                font.clone(),
                                                col(pal.popup_fg),
                                            );
                                            painter.text(
                                                Pos2::new(*x, y),
                                                Align2::LEFT_CENTER,
                                                run.as_str(),
                                                font.clone(),
                                                if matched {
                                                    col(pal.accent)
                                                } else {
                                                    col(pal.popup_fg)
                                                },
                                            );
                                            *x += galley.size().x;
                                            run.clear();
                                        };
                                        for (ci, c) in label.chars().enumerate() {
                                            let matched = matches.contains(&ci);
                                            if matched != run_match && !run.is_empty() {
                                                flush(painter, &mut x, &mut run, run_match);
                                            }
                                            run_match = matched;
                                            run.push(c);
                                        }
                                        flush(painter, &mut x, &mut run, run_match);
                                        if !hint.is_empty() {
                                            painter.text(
                                                Pos2::new(rect.right() - 8.0, y),
                                                Align2::RIGHT_CENTER,
                                                &hint,
                                                FontId::proportional(11.5),
                                                col(pal.sidebar_dim),
                                            );
                                        }
                                    },
                                );
                                if resp.clicked() {
                                    chosen = Some(item.position);
                                }
                            }
                        });
                    if palette.managed && !palette.footer_hint.is_empty() {
                        ui.separator();
                        ui.label(
                            egui::RichText::new(&palette.footer_hint)
                                .color(col(pal.sidebar_dim))
                                .size(12.0),
                        );
                    }
                });
            if let Some(position) = chosen {
                if let Some(p) = &mut self.app.palette {
                    p.selected = position;
                }
                input::apply_key(&mut self.app, KeyInput::plain(Key::Enter));
            }
        }
        if let Some(dialog) = &view.dialog {
            // Modal dim: the editor behind must not take clicks.
            let screen = ctx.content_rect();
            egui::Area::new(egui::Id::new("dialog-dim"))
                .fixed_pos(screen.min)
                .order(egui::Order::Middle)
                .show(ctx, |ui| {
                    let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::click());
                    ui.painter()
                        .rect_filled(rect, 0.0, Color32::from_black_alpha(140));
                });
            let mut chosen: Option<usize> = None;
            egui::Window::new(&dialog.title)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .frame(egui::Frame::new().fill(col(pal.popup_bg)))
                .show(ctx, |ui| {
                    ui.set_max_width(480.0);
                    ui.label(egui::RichText::new(&dialog.message).color(col(pal.fg)));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        for (i, label) in dialog.buttons.iter().enumerate() {
                            if chip(ui, &pal, label, i == dialog.selected).clicked() {
                                chosen = Some(i);
                            }
                        }
                    });
                });
            if let Some(i) = chosen {
                if let Some(d) = &mut self.app.dialog {
                    d.selected = i;
                }
                input::apply_key(&mut self.app, KeyInput::plain(Key::Enter));
            }
        }
        if !view.toasts.is_empty() {
            egui::Area::new(egui::Id::new("toasts"))
                .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-12.0, -36.0))
                .show(ctx, |ui| {
                    for toast in &view.toasts {
                        let color = match toast.kind {
                            crate::app::ToastKind::Error => col(pal.error),
                            crate::app::ToastKind::Success => col(pal.success),
                            crate::app::ToastKind::Info => col(pal.popup_fg),
                        };
                        egui::Frame::new()
                            .fill(col(pal.popup_bg))
                            .stroke(Stroke::new(1.0_f32, color))
                            .corner_radius(6.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                ui.set_max_width(420.0);
                                ui.label(egui::RichText::new(&toast.text).color(color).size(12.0));
                            });
                        ui.add_space(4.0);
                    }
                });
        }
    }
}
