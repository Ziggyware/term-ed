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
                                ui.set_max_width(720.0);
                                egui::ScrollArea::vertical()
                                    .max_height(400.0)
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
                                ui.set_max_width(720.0);
                                ui.label(
                                    egui::RichText::new(hover)
                                        .color(col(pal.popup_fg))
                                        .size(12.5),
                                );
                            });
                    });
            }
            // Multi-line ghost completion: dim italic block under the
            // caret with source/confidence/grounding and accept
            // granularity buttons (same commands as the keys).
            if let Some(ghost) = &view.intelli.ghost {
                let mut action: Option<Command> = None;
                egui::Area::new(egui::Id::new("multiline-ghost"))
                    .fixed_pos(Pos2::new(
                        self.caret_rect.left(),
                        self.caret_rect.bottom() + 4.0,
                    ))
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(col(pal.popup_bg))
                            .stroke(Stroke::new(1.0_f32, col(pal.border)))
                            .corner_radius(6.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                ui.set_max_width(820.0);
                                let alpha = (ghost.opacity.clamp(5, 100) as f32) / 100.0;
                                let fg = col(pal.popup_dim).gamma_multiply(alpha);
                                let mut header = format!("✦ {}", ghost.source);
                                if ghost.show_confidence {
                                    header.push_str(&format!(
                                        " · {}% confidence · {}% grounded",
                                        ghost.confidence, ghost.grounding_pct
                                    ));
                                }
                                if ghost.total > 1 {
                                    header.push_str(&format!(
                                        " · {}/{}",
                                        ghost.selected + 1,
                                        ghost.total
                                    ));
                                }
                                if ghost.streaming {
                                    header.push_str(" · streaming…");
                                } else if ghost.latency_ms > 0 {
                                    header.push_str(&format!(" · {} ms", ghost.latency_ms));
                                }
                                ui.label(
                                    egui::RichText::new(header)
                                        .color(col(pal.sidebar_dim))
                                        .size(11.0),
                                );
                                egui::ScrollArea::vertical()
                                    .max_height(360.0)
                                    .show(ui, |ui| {
                                        let mut text = egui::RichText::new(&ghost.text)
                                            .color(fg)
                                            .font(FontId::monospace(13.0));
                                        if ghost.italic {
                                            text = text.italics();
                                        }
                                        ui.label(text);
                                    });
                                ui.horizontal(|ui| {
                                    for (label, cmd) in [
                                        ("Accept (Tab)", Command::MlcAcceptAll),
                                        ("Line", Command::MlcAcceptLine),
                                        ("Block", Command::MlcAcceptBlock),
                                        ("Word", Command::MlcAcceptWord),
                                        ("Next", Command::MlcNext),
                                        ("Dismiss", Command::MlcDismiss),
                                    ] {
                                        if ui.small_button(label).clicked() {
                                            action = Some(cmd);
                                        }
                                    }
                                });
                            });
                    });
                if let Some(cmd) = action {
                    self.app.run(cmd);
                }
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
            let mut chip_action: Option<crate::core::palette_info::ChipAction> = None;
            // Near-fullscreen by default (Michael, 2027-01-01: the
            // palette was too small to read descriptions).
            let (win_w, win_h) = match palette.size.as_str() {
                "compact" => (680.0, 480.0),
                "fullscreen" => (screen.width() * 0.98, screen.height() * 0.94),
                _ => (screen.width() * 0.92, screen.height() * 0.86),
            };
            let win_pos = Pos2::new(
                screen.center().x - win_w / 2.0,
                screen.center().y - win_h / 2.0,
            );
            egui::Window::new(palette.title)
                .order(egui::Order::Foreground)
                .collapsible(false)
                .resizable(true)
                .fixed_pos(win_pos)
                .fixed_size(Vec2::new(win_w, win_h))
                .frame(egui::Frame::new().fill(col(pal.popup_bg)))
                .show(ctx, |ui| {
                    ui.set_min_size(Vec2::new(win_w - 16.0, win_h - 40.0));
                    // Input row with real caret position / placeholder.
                    let (display, dim) = if palette.input.is_empty() {
                        (format!("› {}", palette.placeholder), true)
                    } else {
                        let chars: Vec<char> = palette.input.chars().collect();
                        let cursor = palette.cursor.min(chars.len());
                        let before: String = chars[..cursor].iter().collect();
                        let after: String = chars[cursor..].iter().collect();
                        (format!("› {before}▏{after}"), false)
                    };
                    let count_text = if palette.total_rows > 0 {
                        format!("{} / {}", palette.matched_rows, palette.total_rows)
                    } else {
                        format!("{}", palette.items.len())
                    };
                    let resp = row(ui, &pal, true, false, true, false, 34.0, |painter, rect| {
                        painter.text(
                            Pos2::new(rect.left() + 10.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            &display,
                            FontId::proportional(16.0),
                            if dim {
                                col(pal.sidebar_dim)
                            } else {
                                col(pal.fg)
                            },
                        );
                        painter.text(
                            Pos2::new(rect.right() - 10.0, rect.center().y),
                            Align2::RIGHT_CENTER,
                            &count_text,
                            FontId::proportional(12.0),
                            col(pal.sidebar_dim),
                        );
                    });
                    let _ = resp;
                    // Filter chips with live counts; click or use keys
                    // (Tab domain, Ctrl+K category, Ctrl+R recent,
                    // Ctrl+B bound, Ctrl+I invented, Ctrl+E effect,
                    // Ctrl+0 clear).
                    if !palette.chips.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            for c in &palette.chips {
                                let text =
                                    format!("{} {} · {}", c.label, c.count, c.key);
                                if chip(ui, &pal, &text, c.active).clicked() {
                                    chip_action = Some(c.action.clone());
                                }
                            }
                        });
                    }
                    if !palette.filter_summary.is_empty() {
                        ui.label(
                            egui::RichText::new(&palette.filter_summary)
                                .color(col(pal.accent))
                                .size(12.5),
                        );
                    }
                    ui.separator();
                    if palette.items.is_empty() {
                        ui.label(
                            egui::RichText::new(
                                "No matching results — Ctrl+0 clears filters",
                            )
                            .color(col(pal.sidebar_dim))
                            .size(14.0),
                        );
                    }
                    let body_h = (win_h - 190.0).max(160.0);
                    let detail_w = if palette.detail_on && palette.detail.is_some() {
                        (win_w * 0.36).max(280.0)
                    } else {
                        0.0
                    };
                    ui.horizontal_top(|ui| {
                        let list_w = (win_w - detail_w - 36.0).max(320.0);
                        ui.vertical(|ui| {
                            ui.set_width(list_w);
                            egui::ScrollArea::vertical()
                                .id_salt("palette-list")
                                .max_height(body_h)
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    for item in &palette.items {
                                        let label = item.label.clone();
                                        let desc = if palette.managed {
                                            String::new()
                                        } else {
                                            item.description.clone()
                                        };
                                        let keys = item.keys.clone();
                                        let tags = if item.category.is_empty() {
                                            String::new()
                                        } else {
                                            let mut s = format!(
                                                "{} · {}",
                                                item.category, item.domain
                                            );
                                            if item.usage > 0 {
                                                s.push_str(&format!(
                                                    " · used {}×",
                                                    item.usage
                                                ));
                                            }
                                            s
                                        };
                                        let matches = item.match_positions.clone();
                                        let comfortable =
                                            palette.density != "compact" && !desc.is_empty();
                                        let row_h = if comfortable { 46.0 } else { 26.0 };
                                        let resp = row(
                                            ui,
                                            &pal,
                                            item.selected,
                                            false,
                                            true,
                                            palette_reveal,
                                            row_h,
                                            |painter, rect| {
                                                let font = FontId::proportional(14.5);
                                                let title_y = if comfortable {
                                                    rect.top() + 13.0
                                                } else {
                                                    rect.center().y
                                                };
                                                let mut x = rect.left() + 10.0;
                                                let mut run = String::new();
                                                let mut run_match = false;
                                                let mut flush =
                                                    |painter: &egui::Painter,
                                                     x: &mut f32,
                                                     run: &mut String,
                                                     matched: bool| {
                                                        if run.is_empty() {
                                                            return;
                                                        }
                                                        let galley = painter
                                                            .layout_no_wrap(
                                                                run.clone(),
                                                                font.clone(),
                                                                col(pal.popup_fg),
                                                            );
                                                        painter.text(
                                                            Pos2::new(*x, title_y),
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
                                                        flush(
                                                            painter,
                                                            &mut x,
                                                            &mut run,
                                                            run_match,
                                                        );
                                                    }
                                                    run_match = matched;
                                                    run.push(c);
                                                }
                                                flush(painter, &mut x, &mut run, run_match);
                                                if !keys.is_empty() {
                                                    painter.text(
                                                        Pos2::new(rect.right() - 10.0, title_y),
                                                        Align2::RIGHT_CENTER,
                                                        &keys,
                                                        FontId::proportional(12.0),
                                                        col(pal.sidebar_dim),
                                                    );
                                                }
                                                if comfortable {
                                                    let wrap_w = if tags.is_empty() {
                                                        (rect.width() - 20.0).max(80.0)
                                                    } else {
                                                        (rect.width() * 0.68).max(80.0)
                                                    };
                                                    let galley = painter.layout(
                                                        desc.clone(),
                                                        FontId::proportional(12.5),
                                                        col(pal.sidebar_dim),
                                                        wrap_w,
                                                    );
                                                    painter.galley(
                                                        Pos2::new(
                                                            rect.left() + 10.0,
                                                            rect.top() + 24.0,
                                                        ),
                                                        galley,
                                                        col(pal.sidebar_dim),
                                                    );
                                                    if !tags.is_empty() {
                                                        painter.text(
                                                            Pos2::new(
                                                                rect.right() - 10.0,
                                                                rect.top() + 36.0,
                                                            ),
                                                            Align2::RIGHT_CENTER,
                                                            &tags,
                                                            FontId::proportional(11.0),
                                                            col(pal.sidebar_dim),
                                                        );
                                                    }
                                                }
                                            },
                                        );
                                        if resp.clicked() {
                                            chosen = Some(item.position);
                                        }
                                    }
                                });
                        });
                        if detail_w > 0.0 {
                            if let Some(detail) = &palette.detail {
                                ui.separator();
                                ui.vertical(|ui| {
                                    ui.set_width(detail_w - 12.0);
                                    egui::ScrollArea::vertical()
                                        .id_salt("palette-detail")
                                        .max_height(body_h)
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new(&detail.title)
                                                    .color(col(pal.fg))
                                                    .size(16.0)
                                                    .strong(),
                                            );
                                            ui.add_space(6.0);
                                            ui.label(
                                                egui::RichText::new(&detail.description)
                                                    .color(col(pal.fg))
                                                    .size(13.5),
                                            );
                                            ui.add_space(10.0);
                                            for (label, value) in &detail.lines {
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.label(
                                                        egui::RichText::new(format!(
                                                            "{label}:"
                                                        ))
                                                        .color(col(pal.sidebar_dim))
                                                        .size(12.5)
                                                        .strong(),
                                                    );
                                                    ui.label(
                                                        egui::RichText::new(value)
                                                            .color(col(pal.fg))
                                                            .size(12.5),
                                                    );
                                                });
                                            }
                                            if !detail.related.is_empty() {
                                                ui.add_space(10.0);
                                                ui.label(
                                                    egui::RichText::new("Related")
                                                        .color(col(pal.accent))
                                                        .size(13.0)
                                                        .strong(),
                                                );
                                                for rel in &detail.related {
                                                    ui.label(
                                                        egui::RichText::new(format!(
                                                            "· {rel}"
                                                        ))
                                                        .color(col(pal.sidebar_dim))
                                                        .size(12.5),
                                                    );
                                                }
                                            }
                                        });
                                });
                            }
                        }
                    });
                    ui.separator();
                    if palette.managed && !palette.footer_hint.is_empty() {
                        ui.label(
                            egui::RichText::new(&palette.footer_hint)
                                .color(col(pal.sidebar_dim))
                                .size(12.5),
                        );
                    } else if !palette.chips.is_empty() {
                        ui.label(
                            egui::RichText::new(
                                "Tab domain · Ctrl+K category · Ctrl+R recent · Ctrl+B bound · Ctrl+I invented · Ctrl+E effect · Ctrl+0 clear · ↑↓ PgUp/PgDn · Enter run · Esc close",
                            )
                            .color(col(pal.sidebar_dim))
                            .size(12.0),
                        );
                    }
                });
            if let Some(action) = chip_action {
                if let Some(p) = &mut self.app.palette {
                    crate::core::palette_info::apply_chip(&mut p.filters, action);
                    p.ranked_query = None;
                    p.ranked_tail = Vec::new();
                }
                self.app.refilter();
            }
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
                    ui.set_max_width(640.0);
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
                                ui.set_max_width(560.0);
                                ui.label(egui::RichText::new(&toast.text).color(color).size(12.0));
                            });
                        ui.add_space(4.0);
                    }
                });
        }
    }
}
