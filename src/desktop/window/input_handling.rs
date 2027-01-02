//! egui input translation: key mapping and per-frame event handling.

use super::*;

fn map_key(key: egui::Key) -> Option<Key> {
    Some(match key {
        egui::Key::Enter => Key::Enter,
        egui::Key::Tab => Key::Tab,
        egui::Key::Backspace => Key::Backspace,
        egui::Key::Delete => Key::Delete,
        egui::Key::Escape => Key::Escape,
        egui::Key::ArrowLeft => Key::Left,
        egui::Key::ArrowRight => Key::Right,
        egui::Key::ArrowUp => Key::Up,
        egui::Key::ArrowDown => Key::Down,
        egui::Key::Home => Key::Home,
        egui::Key::End => Key::End,
        egui::Key::PageUp => Key::PageUp,
        egui::Key::PageDown => Key::PageDown,
        egui::Key::Insert => Key::Insert,
        egui::Key::F1 => Key::F(1),
        egui::Key::F2 => Key::F(2),
        egui::Key::F3 => Key::F(3),
        egui::Key::F4 => Key::F(4),
        egui::Key::F5 => Key::F(5),
        egui::Key::F6 => Key::F(6),
        egui::Key::F7 => Key::F(7),
        egui::Key::F8 => Key::F(8),
        egui::Key::F9 => Key::F(9),
        egui::Key::F10 => Key::F(10),
        egui::Key::F11 => Key::F(11),
        egui::Key::F12 => Key::F(12),
        egui::Key::Space => Key::Char(' '),
        egui::Key::Comma => Key::Char(','),
        egui::Key::Period => Key::Char('.'),
        egui::Key::Slash => Key::Char('/'),
        egui::Key::Backslash => Key::Char('\\'),
        egui::Key::Semicolon => Key::Char(';'),
        egui::Key::Quote => Key::Char('\''),
        egui::Key::OpenBracket => Key::Char('['),
        egui::Key::CloseBracket => Key::Char(']'),
        egui::Key::Minus => Key::Char('-'),
        egui::Key::Equals => Key::Char('='),
        egui::Key::Backtick => Key::Char('`'),
        egui::Key::Colon => Key::Char(':'),
        egui::Key::Pipe => Key::Char('|'),
        egui::Key::Questionmark => Key::Char('?'),
        egui::Key::Exclamationmark => Key::Char('!'),
        egui::Key::Plus => Key::Char('+'),
        egui::Key::OpenCurlyBracket => Key::Char('{'),
        egui::Key::CloseCurlyBracket => Key::Char('}'),
        egui::Key::Num0 => Key::Char('0'),
        egui::Key::Num1 => Key::Char('1'),
        egui::Key::Num2 => Key::Char('2'),
        egui::Key::Num3 => Key::Char('3'),
        egui::Key::Num4 => Key::Char('4'),
        egui::Key::Num5 => Key::Char('5'),
        egui::Key::Num6 => Key::Char('6'),
        egui::Key::Num7 => Key::Char('7'),
        egui::Key::Num8 => Key::Char('8'),
        egui::Key::Num9 => Key::Char('9'),
        other => {
            let name = format!("{other:?}");
            let mut chars = name.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_uppercase() => Key::Char(c.to_ascii_lowercase()),
                _ => return None,
            }
        }
    })
}

impl DesktopApp {
    pub(super) fn handle_input(&mut self, ctx: &egui::Context) {
        // The editor owns the keyboard: egui widget focus would let
        // Space/Enter re-fire the last clicked chip and arrows walk
        // invisible focus. Surrender it every frame.
        if let Some(focused) = ctx.memory(|m| m.focused()) {
            ctx.memory_mut(|m| m.surrender_focus(focused));
        }
        let (events, scroll, hover, mods_now) = ctx.input(|i| {
            (
                i.events.clone(),
                i.smooth_scroll_delta,
                i.pointer.hover_pos(),
                i.modifiers,
            )
        });
        // UE-232 round 42: wheel over an image preview belongs to
        // the image zoom gesture in paint, not editor scroll/zoom.
        let image_preview = self
            .app
            .editor()
            .is_some_and(|e| matches!(e.doc.preview.as_ref(), Some(crate::document::Preview::Image(_))));
        if !image_preview && hover.is_some_and(|p| self.editor_rect.contains(p)) {
            if scroll.y != 0.0 && mods_now.ctrl {
                if scroll.y > 0.0 {
                    self.app.run(Command::ZoomIn);
                } else {
                    self.app.run(Command::ZoomOut);
                }
            } else if scroll.y != 0.0 {
                self.wheel_accum += scroll.y / (self.font_size * 1.35);
                let lines = self.wheel_accum.trunc() as i64;
                if lines != 0 {
                    self.wheel_accum -= lines as f32;
                    self.scroll_top = (self.scroll_top as i64 - lines).max(0) as usize;
                }
            }
            if scroll.x != 0.0 {
                let cols = (scroll.x / 8.0).round() as i64;
                if cols != 0 {
                    self.scroll_col = (self.scroll_col as i64 - cols).max(0) as usize;
                }
            }
        }
        for ev in &events {
            match ev {
                egui::Event::Text(text) => {
                    // Alt+char already ran as a chord; egui-winit still
                    // emits Text for it. AltGr (ctrl+alt) is real text.
                    if !(mods_now.alt && !mods_now.ctrl) {
                        input::apply_text(&mut self.app, text);
                    }
                }
                egui::Event::Paste(text) => input::apply_paste(&mut self.app, text),
                egui::Event::Copy => input::apply_key(&mut self.app, KeyInput::ctrl('c')),
                egui::Event::Cut => input::apply_key(&mut self.app, KeyInput::ctrl('x')),
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    let Some(mapped) = map_key(*key) else {
                        continue;
                    };
                    let mods = Modifiers {
                        ctrl: modifiers.ctrl,
                        alt: modifiers.alt,
                        shift: modifiers.shift,
                        command: modifiers.command,
                    };
                    if matches!(mapped, Key::Char(_)) && !mods.any_chord() {
                        continue;
                    }
                    let key = if *key == egui::Key::Tab && modifiers.shift && !modifiers.ctrl {
                        Key::BackTab
                    } else {
                        mapped
                    };
                    input::apply_key(
                        &mut self.app,
                        KeyInput {
                            key,
                            modifiers: mods,
                        },
                    );
                }
                _ => {}
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.app.quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.app.run(Command::Quit);
        }
    }
}
