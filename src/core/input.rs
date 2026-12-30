//! Shared input translation: one abstract key/mouse vocabulary that every
//! surface produces and the core turns into the exact `App` calls the TUI
//! makes. The TUI feeds crossterm events straight to `App::handle_event`;
//! the desktop surface translates egui events into [`KeyInput`] here, so
//! keybindings, chords, palette routing, sticky modifiers and focus rules
//! exist exactly once, in `App`.

use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

use crate::app::{App, Focus};

/// Abstract key, surface-independent. Printable characters arrive as
/// `Char`; everything else is named.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    BackTab,
    Backspace,
    Delete,
    Escape,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    F(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Platform command key (Cmd on macOS, Win/Super elsewhere). Mapped to
    /// Ctrl for `App`, matching how the TUI treats Ctrl chords.
    pub command: bool,
}

impl Modifiers {
    pub fn any_chord(self) -> bool {
        self.ctrl || self.alt || self.command
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyInput {
    pub key: Key,
    pub modifiers: Modifiers,
}

impl KeyInput {
    pub fn plain(key: Key) -> Self {
        Self {
            key,
            modifiers: Modifiers::default(),
        }
    }

    pub fn ctrl(c: char) -> Self {
        Self {
            key: Key::Char(c),
            modifiers: Modifiers {
                ctrl: true,
                ..Modifiers::default()
            },
        }
    }

    /// The crossterm event `App::handle_event` expects. This is the whole
    /// translation: desktop input becomes indistinguishable from TUI input.
    pub fn to_crossterm(self) -> KeyEvent {
        let mut mods = KeyModifiers::NONE;
        if self.modifiers.ctrl || self.modifiers.command {
            mods |= KeyModifiers::CONTROL;
        }
        if self.modifiers.alt {
            mods |= KeyModifiers::ALT;
        }
        if self.modifiers.shift {
            mods |= KeyModifiers::SHIFT;
        }
        let code = match self.key {
            Key::Char(c) => KeyCode::Char(c),
            Key::Enter => KeyCode::Enter,
            Key::Tab => KeyCode::Tab,
            Key::BackTab => KeyCode::BackTab,
            Key::Backspace => KeyCode::Backspace,
            Key::Delete => KeyCode::Delete,
            Key::Escape => KeyCode::Esc,
            Key::Left => KeyCode::Left,
            Key::Right => KeyCode::Right,
            Key::Up => KeyCode::Up,
            Key::Down => KeyCode::Down,
            Key::Home => KeyCode::Home,
            Key::End => KeyCode::End,
            Key::PageUp => KeyCode::PageUp,
            Key::PageDown => KeyCode::PageDown,
            Key::Insert => KeyCode::Insert,
            Key::F(n) => KeyCode::F(n),
        };
        KeyEvent::new(code, mods)
    }
}

/// Feed one translated key into the app, exactly as a TUI keypress.
pub fn apply_key(app: &mut App, input: KeyInput) {
    app.handle_event(Event::Key(input.to_crossterm()));
}

/// Feed typed text (one `Char` per character, so palette/find/agent
/// routing, sticky modifiers and auto-pairing all behave as in the TUI).
pub fn apply_text(app: &mut App, text: &str) {
    for c in text.chars() {
        if c == '\n' || c == '\r' {
            apply_key(app, KeyInput::plain(Key::Enter));
        } else if !c.is_control() {
            apply_key(app, KeyInput::plain(Key::Char(c)));
        }
    }
}

/// Paste, through the same bracketed-paste path the TUI uses.
pub fn apply_paste(app: &mut App, text: &str) {
    app.handle_event(Event::Paste(text.to_owned()));
}

/// Move the editor caret to a document position (mouse click), extending
/// the selection when `extend` (Shift held / drag).
pub fn click_to_cursor(app: &mut App, line: usize, col: usize, extend: bool) {
    app.focus = Focus::Editor;
    if let Some(editor) = app.editor_mut() {
        editor.move_to(line, col, extend);
    }
}

/// Select the word at a document position (double click).
pub fn double_click_word(app: &mut App, line: usize, col: usize) {
    app.focus = Focus::Editor;
    if let Some(editor) = app.editor_mut() {
        let idx = editor.doc.idx(line, col);
        editor.select_word_at(idx);
    }
}

/// Pure hit-test math shared by surfaces that paint their own editor:
/// pixel offset inside the text area -> (line, char column). Columns are
/// display cells; the caller clamps against the actual line.
pub fn hit_test(
    top_line: usize,
    x_px: f32,
    y_px: f32,
    char_width_px: f32,
    line_height_px: f32,
) -> (usize, usize) {
    let row = if line_height_px > 0.0 {
        (y_px.max(0.0) / line_height_px) as usize
    } else {
        0
    };
    let col = if char_width_px > 0.0 {
        (x_px.max(0.0) / char_width_px).round() as usize
    } else {
        0
    };
    (top_line + row, col)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_chords_translate_to_crossterm() {
        let ev = KeyInput::ctrl('s').to_crossterm();
        assert_eq!(ev.code, KeyCode::Char('s'));
        assert!(ev.modifiers.contains(KeyModifiers::CONTROL));
        let ev = KeyInput {
            key: Key::Char('p'),
            modifiers: Modifiers {
                ctrl: true,
                shift: true,
                ..Modifiers::default()
            },
        }
        .to_crossterm();
        assert!(ev.modifiers.contains(KeyModifiers::CONTROL));
        assert!(ev.modifiers.contains(KeyModifiers::SHIFT));
    }

    #[test]
    fn command_key_maps_to_ctrl() {
        let ev = KeyInput {
            key: Key::Char('p'),
            modifiers: Modifiers {
                command: true,
                ..Modifiers::default()
            },
        }
        .to_crossterm();
        assert!(ev.modifiers.contains(KeyModifiers::CONTROL));
    }

    #[test]
    fn hit_test_maps_pixels_to_line_and_column() {
        assert_eq!(hit_test(10, 0.0, 0.0, 8.0, 16.0), (10, 0));
        assert_eq!(hit_test(10, 25.0, 33.0, 8.0, 16.0), (12, 3));
        assert_eq!(hit_test(0, -5.0, -5.0, 8.0, 16.0), (0, 0));
    }
}
