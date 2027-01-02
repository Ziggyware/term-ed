//! App methods: input (split from app.rs by cohesion).

use super::*;

impl App {
    // ================================================================ input

    pub fn handle_event(&mut self, ev: Event) {
        match ev {
            Event::Key(k) if k.kind != KeyEventKind::Release => self.on_key(k),
            Event::Mouse(m) => self.on_mouse(m),
            Event::Paste(text) => self.on_paste(&text),
            Event::FocusLost => {
                if self.preferences.editor.autosave_on_focus_loss {
                    self.save_all_dirty();
                }
                self.save_session();
            }
            _ => {}
        }
    }

    pub(in crate::app) fn paste_targets_input(&self) -> bool {
        self.palette.is_some()
            || matches!(
                self.focus,
                Focus::Agent | Focus::Find | Focus::Search | Focus::Terminal
            )
    }

    pub(in crate::app) fn on_paste(&mut self, text: &str) {
        if self.dialog.is_some() {
            return;
        }
        let text = crate::clipboard::paste_text(text);
        let text = text.as_ref();
        if text.is_empty() {
            return;
        }
        if self.focus == Focus::Terminal && self.palette.is_none() {
            // The embedded shell has a single-line command field. Pasted text
            // must not submit commands or fall through to the active editor.
            let line = text.trim_end_matches('\n');
            if line.contains('\n') {
                self.toast(
                    "Paste one command at a time into the terminal",
                    ToastKind::Info,
                );
            } else if let Some(term) = self.terminals.iter_mut().find(|t| t.focused) {
                term.insert_text(line);
            }
            return;
        }
        if self.focus == Focus::Agent && self.palette.is_none() {
            let a = &mut self.agent;
            a.input.insert_str(byte_at(&a.input, a.cursor), text);
            a.cursor += text.chars().count();
            return;
        }
        if let Some(p) = &mut self.palette {
            let t = text.replace(['\n', '\r'], "");
            if std::mem::take(&mut p.input_selected) {
                p.input.clear();
                p.cursor = 0;
            }
            p.input.insert_str(byte_at(&p.input, p.cursor), &t);
            p.cursor += t.chars().count();
            self.refilter();
        } else if self.focus == Focus::Find {
            if self.find.query_selected && !self.find.on_replace {
                self.find.query.clear();
                self.find.query_cursor = 0;
                self.find.query_selected = false;
            }
            let t = text.replace(['\n', '\r'], "");
            let (field, cur) = self.find_field();
            field.insert_str(byte_at(field, *cur), &t);
            *cur += t.chars().count();
            if !self.find.on_replace {
                self.update_find();
                self.find_jump(true, true);
            }
        } else if self.focus == Focus::Search {
            if self.search.query_selected && self.search.field == SearchField::Query {
                self.search.query.clear();
                self.search.query_cursor = 0;
                self.search.query_selected = false;
            }
            let t = text.replace(['\n', '\r'], "");
            let (field, cur) = self.search_field_mut();
            field.insert_str(byte_at(field, *cur), &t);
            *cur += t.chars().count();
            self.update_search();
        } else if self.focus == Focus::Editor {
            self.paste_into_editor(text, false);
        }
    }

    pub(in crate::app) fn paste_into_editor(&mut self, text: &str, whole_line: bool) {
        if text.is_empty() {
            return;
        }
        if let Some(e) = self.editor_mut() {
            if e.block.is_some() {
                e.box_paste(text);
            } else if whole_line && e.sel.is_empty() {
                e.insert_lines_above(text);
            } else {
                e.insert_text(text);
            }
            e.scroll_into_view();
        }
    }

    /// Fold latched toolbar modifiers into a key event, then spend the
    /// one-shot ones. Locked Shift is "selection mode" and locked Alt+Shift
    /// is "box mode": they steer movement keys but let typing through, so
    /// you can type into a box selection or replace a selection normally.
    pub(in crate::app) fn apply_sticky(&self, mut k: KeyEvent) -> KeyEvent {
        let m = self.mods;
        let typing = matches!(
            k.code,
            KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete | KeyCode::Enter
        );
        let applies = |latch: Latch, is_shift_or_alt: bool, is_shift: bool| match latch {
            Latch::Off => false,
            Latch::Once => true,
            Latch::Locked => {
                if m.box_mode() && is_shift_or_alt || is_shift {
                    !typing
                } else {
                    true
                }
            }
        };
        if applies(m.ctrl, false, false) {
            k.modifiers |= KeyModifiers::CONTROL;
        }
        if applies(m.alt, true, false) {
            k.modifiers |= KeyModifiers::ALT;
        }
        if applies(m.shift, true, true) {
            k.modifiers |= KeyModifiers::SHIFT;
            if let KeyCode::Char(c) = k.code
                && !k
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            {
                k.code = KeyCode::Char(c.to_uppercase().next().unwrap_or(c));
            }
        }
        k
    }

    /// Synthesize a key press (touch toolbar).
    pub fn press(&mut self, code: KeyCode) {
        self.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    pub(in crate::app) fn on_key(&mut self, k: KeyEvent) {
        let typing = matches!(
            k.code,
            KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete | KeyCode::Enter
        );
        let esc = k.code == KeyCode::Esc;
        self.on_key_inner(k);
        self.mods.spend();
        if esc {
            // Esc always releases latched/locked modifiers.
            self.mods.clear();
        } else if typing && self.mods.select_mode() && self.focus == Focus::Editor {
            // Typing over a selection ends selection mode.
            self.mods.shift = Latch::Off;
        }
    }

    pub(in crate::app) fn on_key_inner(&mut self, mut k: KeyEvent) {
        // Some phone keyboards send LF for Return, which arrives as Ctrl+J.
        if k.code == KeyCode::Char('j') && k.modifiers == KeyModifiers::CONTROL {
            k = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        }
        if self.mods.any() {
            k = self.apply_sticky(k);
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        if k.code == KeyCode::Tab && shift {
            k.code = KeyCode::BackTab;
        }
        // Normalize Ctrl+Shift+<letter>, which may arrive upper- or lower-case.
        let code = match k.code {
            KeyCode::Char(c) if ctrl || alt => KeyCode::Char(c.to_ascii_lowercase()),
            c => c,
        };

        self.alt_paste = false;
        if self.dialog.is_some() {
            self.dialog_key(code);
            return;
        }
        // UE-269: user keybindings (keybindings.txt) win over defaults.
        // Only chorded keys, never while a palette owns input, so plain
        // typing can never be hijacked.
        // UE-293: keybinding recorder captures the next chord, then
        // prompts for the command id to bind it to.
        if self.keybinding_recording && self.palette.is_none() {
            if code == KeyCode::Esc {
                self.keybinding_recording = false;
                self.toast("Keybinding recording cancelled", ToastKind::Info);
                return;
            }
            if ctrl || alt {
                if let KeyCode::Char(c) = code {
                    let mut combo = String::new();
                    if ctrl {
                        combo.push_str("ctrl+");
                    }
                    if alt {
                        combo.push_str("alt+");
                    }
                    if shift {
                        combo.push_str("shift+");
                    }
                    combo.push(c);
                    self.keybinding_recording = false;
                    self.prompt_edit(
                        "Bind Key Chord",
                        "Command id to bind (e.g. save-all, scm.status)",
                        "",
                        crate::management::EditTarget::KeybindingRecord { keys: combo },
                    );
                    return;
                }
            }
        }
        if self.palette.is_none() && (ctrl || alt) && !self.user_keybindings.is_empty() {
            let key_name = match code {
                KeyCode::Char(c) => Some(c.to_string()),
                KeyCode::F(n) => Some(format!("f{n}")),
                _ => None,
            };
            if let Some(key_name) = key_name {
                let mut combo = String::new();
                if ctrl {
                    combo.push_str("ctrl+");
                }
                if alt {
                    combo.push_str("alt+");
                }
                if shift {
                    combo.push_str("shift+");
                }
                combo.push_str(&key_name);
                // UE-293: chord sequences (ctrl+k ctrl+c) via dispatcher;
                // single chords keep firing immediately.
                let bindings = self.user_keybindings.clone();
                match self.chord_dispatcher.feed(&bindings, &combo) {
                    crate::core::keybindings::ChordOutcome::Fired(id) => {
                        self.chord_pending_since = None;
                        if let Some(entry) = crate::core::registry::by_id(&id) {
                            self.run(entry.cmd);
                        }
                        return;
                    }
                    crate::core::keybindings::ChordOutcome::Pending { prefix, .. } => {
                        self.chord_pending_since = Some(Instant::now());
                        self.toast(
                            format!("{prefix} … waiting for next chord"),
                            ToastKind::Info,
                        );
                        return;
                    }
                    crate::core::keybindings::ChordOutcome::NoMatch => {
                        self.chord_pending_since = None;
                    }
                }
            }
        }
        // Keep project search and the documented menu mnemonics global, even
        // when a terminal or another docked panel currently owns input.
        if ctrl && shift && code == KeyCode::Char('i') {
            self.palette = None;
            self.run(Command::FindInFiles);
            return;
        }
        if alt && !ctrl && !shift {
            match code {
                KeyCode::Char('e') => {
                    self.run(Command::CommandPalette);
                    return;
                }
                KeyCode::Char('i') => {
                    self.palette = None;
                    self.run(Command::Find);
                    return;
                }
                _ => {}
            }
        }
        self.alt_paste = alt && !ctrl && !shift && code == KeyCode::Char('v');
        if (ctrl && code == KeyCode::Char('v') && !alt
            || shift && code == KeyCode::Insert
            || self.alt_paste && self.palette.is_none())
            && self.paste_targets_input()
        {
            let text = self.clipboard.get();
            self.on_paste(&text);
            return;
        }
        if self.palette.is_some() {
            if alt && !ctrl {
                if let KeyCode::Char(letter) = code
                    && self
                        .palette
                        .as_ref()
                        .is_some_and(|p| p.mode == PaletteMode::Commands)
                    && let Some(cmd) = crate::commands::menu_command(letter)
                {
                    self.palette = None;
                    self.run(cmd);
                }
                return;
            }
            self.palette_key(code, ctrl);
            return;
        }
        if self.mcp_utility.is_some() {
            self.mcp_utility_key(code, ctrl, alt);
            return;
        }

        if self.chord {
            self.chord = false;
            let cmd = match code {
                KeyCode::Char('t') => Some(Command::SelectTheme),
                KeyCode::Char('a') => Some(Command::AgentToggle),
                KeyCode::Char('m') => Some(if ctrl {
                    Command::SelectLanguage
                } else {
                    Command::ToggleMinimap
                }),
                KeyCode::Char('w') => Some(Command::ToggleWhitespace),
                KeyCode::Char('i') => Some(if ctrl {
                    Command::Hover
                } else {
                    Command::ToggleIndentGuides
                }),
                KeyCode::Char('l') => Some(Command::ToggleLineNumbers),
                KeyCode::Char('s') => Some(if ctrl {
                    Command::ShowKeybindings
                } else {
                    Command::SaveAll
                }),
                KeyCode::Char('b') => Some(if ctrl {
                    Command::ToggleBookmark
                } else {
                    Command::NextBookmark
                }),
                KeyCode::Char('z') => Some(Command::ToggleZenMode),
                KeyCode::Char('f') if ctrl => Some(Command::FormatSelection),
                _ => None,
            };
            if let Some(c) = cmd {
                self.run(c);
            }
            return;
        }

        // Route input to a focused terminal window.
        if self.terminal_focused && self.focus == Focus::Terminal {
            // Window-management keys must reach the dock while a terminal owns input.
            let window_cmd = match code {
                KeyCode::F(1) => Some(Command::CommandPalette),
                KeyCode::Char('p') if ctrl && shift => Some(Command::CommandPalette),
                KeyCode::F(6) if shift => Some(Command::FocusPrevTerminal),
                KeyCode::F(6) => Some(Command::FocusNextTerminal),
                KeyCode::Char('w') if ctrl => Some(Command::CloseTerminal),
                _ => None,
            };
            if let Some(c) = window_cmd {
                self.run(c);
                return;
            }
            if let Some(term) = self.terminals.iter_mut().find(|t| t.focused) {
                match code {
                    KeyCode::Enter => term.submit_input(),
                    KeyCode::Backspace => term.backspace(),
                    KeyCode::Delete => term.delete_forward(),
                    KeyCode::Left => term.move_left(),
                    KeyCode::Right => term.move_right(),
                    KeyCode::Char(c) if !ctrl && !alt => term.type_char(c),
                    KeyCode::Esc => {
                        self.terminal_focused = false;
                        self.focus = Focus::Editor;
                        if !self.editors.is_empty() {
                            for t in &mut self.terminals {
                                t.focused = false;
                            }
                        }
                    }
                    _ => {}
                }
                self.dock.sync_focus_from_terminals(&self.terminals);
                return;
            }
        }

        // Global bindings.
        let global = match (code, ctrl, shift, alt) {
            (KeyCode::Char('p'), true, true, _) | (KeyCode::F(1), ..) => {
                Some(Command::CommandPalette)
            }
            // Ctrl+Alt+P is the plugin manager, so it has to be matched
            // before plain Ctrl+P opens quick open.
            (KeyCode::Char('p'), true, _, true) => Some(Command::Plugins),
            (KeyCode::Char('p'), true, false, _) | (KeyCode::Char('o'), true, false, _) => {
                Some(Command::QuickOpen)
            }
            (KeyCode::Char(','), true, ..) => Some(Command::Settings),
            // UE-229: invented AI actions for this context.
            (KeyCode::Char('a'), true, _, true) => Some(Command::OpenAiMenu),
            (KeyCode::Char('q'), true, ..) => Some(Command::Quit),
            (KeyCode::Char('n'), true, ..) => Some(Command::NewFile),
            (KeyCode::Char('s'), true, _, true) => Some(Command::SaveAs),
            (KeyCode::Char('s'), true, true, _) => Some(Command::SaveAs),
            (KeyCode::Char('s'), true, ..) => Some(Command::Save),
            (KeyCode::Char('w'), true, ..) => Some(Command::CloseTab),
            (KeyCode::Char('b'), true, ..) => Some(Command::ToggleSidebar),
            (KeyCode::Char('e'), true, true, _) | (KeyCode::Char('e'), true, ..) => {
                Some(Command::FocusExplorer)
            }
            (KeyCode::PageDown, true, ..) | (KeyCode::Tab, true, false, _) => {
                Some(Command::NextTab)
            }
            (KeyCode::PageUp, true, ..) | (KeyCode::BackTab, true, ..) => Some(Command::PrevTab),
            (KeyCode::Char('i'), true, true, _) => Some(Command::FindInFiles),
            (KeyCode::Char('h'), true, true, _) => Some(Command::ReplaceInFiles),
            (KeyCode::Char('f'), true, false, true) => Some(Command::FindRelated),
            (KeyCode::Char('f'), true, ..) => Some(Command::Find),
            (KeyCode::Char('h'), true, ..) => Some(Command::Replace),
            (KeyCode::Char('g'), true, ..) => Some(Command::GotoLine),
            (KeyCode::F(3), _, true, _) => Some(Command::FindPrev),
            (KeyCode::F(3), ..) => Some(Command::FindNext),
            (KeyCode::F(8), false, false, false) => Some(Command::NextTheme),
            // Code intelligence. F12/Shift+F12/Shift+F2 follow the convention
            // most editors use, so muscle memory carries over.
            (KeyCode::F(12), _, false, false) => Some(Command::GotoDefinition),
            (KeyCode::F(12), _, true, _) => Some(Command::FindReferences),
            (KeyCode::F(2), true, _, _) => Some(Command::InspectSymbol),
            (KeyCode::F(2), ..) => Some(Command::RenameSymbol),
            (KeyCode::Char(' '), true, true, _) => Some(Command::ContextMenu),
            // Ctrl+Space arrives as Char(' ')+CONTROL under the kitty
            // protocol but as a NUL byte (Char('\0'), modifiers vary) from
            // Windows consoles without it — accept every encoding.
            (KeyCode::Char(' '), true, false, _) | (KeyCode::Char('\0'), ..) => {
                Some(Command::Completion)
            }
            (KeyCode::Char('.'), true, ..) => Some(Command::CodeActions),
            (KeyCode::Char('f'), false, true, true) => Some(Command::FormatDocument),
            (KeyCode::Char('o'), true, true, _) => Some(Command::DocumentSymbols),
            (KeyCode::Char('t'), true, true, _) => Some(Command::ReopenClosedTab),
            (KeyCode::Char('t'), true, false, _) => Some(Command::WorkspaceSymbols),
            (KeyCode::Char('m'), true, true, _) => Some(Command::Problems),
            (KeyCode::F(8), _, true, true) => Some(Command::PrevDiagnostic),
            (KeyCode::F(8), _, _, true) => Some(Command::NextDiagnostic),
            (KeyCode::F(6), _, true, _) => Some(Command::FocusPrevTerminal),
            (KeyCode::F(6), ..) => Some(Command::FocusNextTerminal),
            (KeyCode::Char('`'), true, ..) => Some(Command::NewTerminal),
            (KeyCode::Left, false, _, true) => Some(Command::JumpBack),
            (KeyCode::Right, false, _, true) => Some(Command::JumpForward),
            (KeyCode::Char('='), true, ..) | (KeyCode::Char('+'), true, ..) => {
                Some(Command::ZoomIn)
            }
            (KeyCode::Char('-'), true, ..) => Some(Command::ZoomOut),
            (KeyCode::Char('0'), true, ..) => Some(Command::ZoomReset),
            _ => None,
        };
        if let Some(c) = global {
            self.run(c);
            return;
        }
        if let Some((pi, ci)) = self.plugins.key_action(code, k.modifiers) {
            self.run_plugin(pi, ci);
            return;
        }
        if ctrl && code == KeyCode::Char('k') {
            self.chord = true;
            return;
        }
        if alt && !ctrl && code == KeyCode::Char('z') {
            self.run(Command::ToggleWordWrap);
            return;
        }
        if alt
            && !ctrl
            && let KeyCode::Char(c @ '1'..='9') = code
        {
            let i = c as usize - '1' as usize;
            if i < self.editors.len() {
                self.active = i;
                self.focus = Focus::Editor;
            }
            return;
        }

        match self.focus {
            Focus::Find => self.find_key(code, ctrl, shift, alt),
            Focus::Search => self.search_key(code, ctrl, shift, alt),
            Focus::Agent => self.agent_key(code, ctrl, shift, alt),
            Focus::Explorer => {
                if shift && code == KeyCode::Enter {
                    self.run(Command::OpenArchiveFile);
                } else {
                    self.explorer_key(code);
                }
            }
            Focus::Editor => self.editor_key(code, ctrl, shift, alt),
            // Terminal input is routed to the focused terminal above.
            Focus::Terminal => {}
            // Palette input is routed to palette_key above.
            Focus::Palette => {}
        }
    }

    pub(in crate::app) fn editor_key(&mut self, code: KeyCode, ctrl: bool, shift: bool, alt: bool) {
        if !ctrl
            && !alt
            && self
                .editor()
                .is_some_and(|e| matches!(e.doc.preview, Some(crate::document::Preview::Image(_))))
        {
            match code {
                KeyCode::Char('+') | KeyCode::Char('=') => self.run(Command::ImageZoomIn),
                KeyCode::Char('-') => self.run(Command::ImageZoomOut),
                KeyCode::Char('0') | KeyCode::Home => self.run(Command::ImageFit),
                KeyCode::Char('1') => self.run(Command::ImageActualSize),
                _ => {
                    if let Some(crate::document::Preview::Image(image)) =
                        self.editor_mut().and_then(|e| e.doc.preview.as_mut())
                    {
                        image.key(code);
                    }
                }
            }
            return;
        }
        if self.mlc_key(code, ctrl, shift, alt) {
            return;
        }
        if !ctrl && !alt && self.lsp_completion_key(code) {
            return;
        }
        let cmd = match (code, ctrl, shift, alt) {
            (KeyCode::Char('z'), true, true, _) => Some(Command::Redo),
            (KeyCode::Char('z'), true, ..) => Some(Command::Undo),
            (KeyCode::Char('y'), true, ..) => Some(Command::Redo),
            (KeyCode::Char('x'), true, ..) => Some(Command::Cut),
            (KeyCode::Char('c'), true, ..) | (KeyCode::Insert, true, ..) => Some(Command::Copy),
            (KeyCode::Char('v'), true, ..) | (KeyCode::Insert, _, true, _) => Some(Command::Paste),
            _ if self.alt_paste => Some(Command::Paste),
            (KeyCode::Char('a'), true, ..) => Some(Command::SelectAll),
            (KeyCode::Char('l'), true, ..) => Some(Command::SelectLine),
            (KeyCode::Char('d'), true, true, _) => Some(Command::DuplicateLineDown),
            (KeyCode::Char('d'), true, ..) => Some(Command::SelectNextOccurrence),
            (KeyCode::Char('/'), true, ..) | (KeyCode::Char('7'), true, ..) => {
                Some(Command::ToggleComment)
            }
            // Legacy terminals encode Ctrl+\ and Ctrl+] as Ctrl+4 and Ctrl+5.
            (KeyCode::Char('\\' | '|' | '4'), true, ..) => Some(Command::GotoBracket),
            (KeyCode::Char(']' | '5'), true, ..) => Some(Command::Indent),
            (KeyCode::Char('['), true, ..) => Some(Command::Outdent),
            (KeyCode::Char('k'), true, true, _) => Some(Command::DeleteLine),
            (KeyCode::Up, false, false, true) => Some(Command::MoveLineUp),
            (KeyCode::Down, false, false, true) => Some(Command::MoveLineDown),
            (KeyCode::Enter, true, true, _) => Some(Command::InsertLineAbove),
            (KeyCode::Enter, true, ..) => Some(Command::InsertLineBelow),
            _ => None,
        };
        if let Some(c) = cmd {
            self.run(c);
            return;
        }
        let find_visible = self.find.visible;
        // UE-297: hidden (folded) lines for fold-aware cursor movement.
        let fold_hidden = if matches!(code, KeyCode::Up | KeyCode::Down) && !ctrl && !alt {
            self.folded_hidden_lines()
        } else {
            Default::default()
        };
        // UE round 41: fold context for PageUp/PageDown landing snap.
        let fold_snap = if matches!(code, KeyCode::PageUp | KeyCode::PageDown) {
            self.fold_snap_context()
        } else {
            None
        };
        let Some(e) = self.editors.get_mut(self.active) else {
            return;
        };
        // Visual Studio box selection: Alt+Shift+arrows.
        if alt && shift && !ctrl {
            let (dl, dc) = match code {
                KeyCode::Up => (-1, 0),
                KeyCode::Down => (1, 0),
                KeyCode::Left => (0, -1),
                KeyCode::Right => (0, 1),
                KeyCode::PageUp => (-(e.view_height.max(2) as isize - 1), 0),
                KeyCode::PageDown => (e.view_height.max(2) as isize - 1, 0),
                _ => (0, 0),
            };
            if (dl, dc) != (0, 0) {
                e.box_extend(dl, dc);
                e.scroll_into_view();
                return;
            }
        }
        if e.block.is_some() {
            let handled = match code {
                KeyCode::Char(c) if !ctrl && !alt => {
                    e.box_type(&c.to_string());
                    true
                }
                KeyCode::Tab => {
                    let unit = e.doc.indent.unit();
                    e.box_type(&unit);
                    true
                }
                KeyCode::Backspace => {
                    e.box_backspace();
                    true
                }
                KeyCode::Delete => {
                    e.box_delete();
                    true
                }
                KeyCode::Esc => {
                    e.box_clear();
                    true
                }
                _ => {
                    // Any other key leaves box mode and acts normally.
                    e.box_clear();
                    false
                }
            };
            if handled {
                e.scroll_into_view();
                return;
            }
        }
        match code {
            KeyCode::Esc => {
                if self.search.visible {
                    self.search.visible = false;
                } else if find_visible {
                    self.find.visible = false;
                } else {
                    e.sel = Selection::caret(e.sel.head);
                }
            }
            KeyCode::Left if ctrl => e.move_word(false, shift),
            KeyCode::Right if ctrl => e.move_word(true, shift),
            KeyCode::Left => e.move_horizontal(-1, shift),
            KeyCode::Right => e.move_horizontal(1, shift),
            KeyCode::Up if ctrl => {
                e.scroll_by(-1);
                return;
            }
            KeyCode::Down if ctrl => {
                e.scroll_by(1);
                return;
            }
            // UE-297: fold-aware vertical movement — skip hidden lines.
            KeyCode::Up | KeyCode::Down => {
                let delta: isize = if code == KeyCode::Up { -1 } else { 1 };
                e.move_vertical(delta, shift);
                let total = e.doc.len_lines();
                let mut guard = 0;
                while fold_hidden.contains(&e.cursor().0) && guard < total {
                    let before = e.cursor().0;
                    e.move_vertical(delta, shift);
                    if e.cursor().0 == before {
                        break;
                    }
                    guard += 1;
                }
            }
            KeyCode::Home if ctrl => e.doc_start(shift),
            KeyCode::End if ctrl => e.doc_end(shift),
            KeyCode::Home => e.home(shift),
            KeyCode::End => e.end(shift),
            KeyCode::PageUp | KeyCode::PageDown => {
                let down = code == KeyCode::PageDown;
                e.page(down, shift);
                if let Some((state, ranges)) = &fold_snap {
                    let (line, col) = e.cursor();
                    let snapped = state.snap_dir(
                        line,
                        ranges,
                        if down { 1 } else { -1 },
                        e.doc.len_lines(),
                    );
                    if snapped != line {
                        e.move_to(snapped, col, shift);
                    }
                }
            }
            KeyCode::Backspace if ctrl || alt => e.delete_word(false),
            KeyCode::Delete if ctrl => e.delete_word(true),
            KeyCode::Backspace => e.backspace(),
            KeyCode::Delete => e.delete_forward(),
            KeyCode::Enter => e.newline(),
            KeyCode::Tab => e.tab_key(),
            KeyCode::BackTab => e.indent_lines(false),
            KeyCode::Char(c) if !ctrl && !alt => e.type_char(c),
            _ => return,
        }
        e.scroll_into_view();
        let typed = match code {
            KeyCode::Char(c) if !ctrl && !alt => Some(c),
            _ => None,
        };
        // UE-294: typed text is captured into a recording macro.
        if let Some(c) = typed
            && self.macro_recorder.is_recording()
            && !self.macro_playing
        {
            self.macro_recorder.record_text(&c.to_string());
        }
        self.lsp_after_type(typed);
        self.mlc_after_type(if code == KeyCode::Enter {
            Some('\n')
        } else {
            typed
        });
    }

    /// UE-239: enclosing scope lines pinned above the viewport (desktop
    /// paints them; empty when sticky scroll is off).
    pub fn sticky_scroll_lines(&self) -> Vec<(usize, String)> {
        if !self.preferences.editor.sticky_scroll {
            return Vec::new();
        }
        let Some(e) = self.editor() else {
            return Vec::new();
        };
        let top = e.scroll_line;
        if top == 0 {
            return Vec::new();
        }
        let lines = self.doc_lines();
        crate::core::folding::sticky_scopes(&lines, top, 4)
            .into_iter()
            .map(|l| (l, lines[l].trim_end().to_string()))
            .collect()
    }

    // ================================================================ mouse

    pub(in crate::app) fn on_mouse(&mut self, m: MouseEvent) {
        let pos = Position::new(m.column, m.row);
        let l = self.layout.clone();
        let (cw, ch) = self.image_cell_pixels;
        let image_viewport = (
            u32::from(cw) * u32::from(l.text.width),
            u32::from(ch) * u32::from(l.text.height),
        );
        match m.kind {
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let wheel = self.preferences.editor.mouse_wheel_lines.max(1) as isize;
                let d: isize = if m.kind == MouseEventKind::ScrollDown {
                    wheel
                } else {
                    -wheel
                };
                if self.palette.is_some() {
                    if let Some(p) = &mut self.palette {
                        let n = p.filtered.len();
                        p.selected = (p.selected as isize + d.signum())
                            .clamp(0, n.saturating_sub(1) as isize)
                            as usize;
                    }
                } else if self.search.visible && l.search_list.contains(pos) {
                    let rows = self.search_row_count();
                    let max = rows.saturating_sub(l.search_list.height as usize);
                    self.search.scroll =
                        (self.search.scroll as isize + d).clamp(0, max as isize) as usize;
                } else if l.agent_panel.contains(pos) {
                    let a = &mut self.agent;
                    a.scroll = (a.scroll as isize - d).max(0) as usize;
                    self.agent_selection = None;
                    self.agent_selection_text = String::new();
                } else if l.sidebar.contains(pos) {
                    let max = self
                        .explorer
                        .entries
                        .len()
                        .saturating_sub(l.sidebar_list.height as usize);
                    self.explorer.scroll =
                        (self.explorer.scroll as isize + d).clamp(0, max as isize) as usize;
                } else if let Some(e) = self.editor_mut() {
                    if let Some(crate::document::Preview::Image(image)) = e.doc.preview.as_mut() {
                        image.zoom_at_size(
                            if d > 0 { -1 } else { 1 },
                            image_viewport.0,
                            image_viewport.1,
                        );
                        return;
                    }
                    if m.modifiers.contains(KeyModifiers::SHIFT) {
                        e.scroll_col = (e.scroll_col as isize + d * 2).max(0) as usize;
                    } else {
                        e.scroll_by(d);
                    }
                }
            }
            MouseEventKind::Down(MouseButton::Left) => self.mouse_down(pos, m.modifiers),
            MouseEventKind::Drag(MouseButton::Left) => self.mouse_drag(pos),
            MouseEventKind::Up(_) => self.drag = None,
            MouseEventKind::Down(MouseButton::Middle) => {
                if let Some((_, _, i)) = l.tabs.iter().find(|(r, _, _)| r.contains(pos)) {
                    self.request_close(PendingClose::Tab(*i));
                }
            }
            _ => {}
        }
    }

    pub(in crate::app) fn click_count(&mut self, pos: Position) -> u8 {
        let now = Instant::now();
        let count = match self.last_click {
            Some((t, x, y, c))
                if now.duration_since(t) < Duration::from_millis(400)
                    && x == pos.x
                    && y == pos.y =>
            {
                c % 3 + 1
            }
            _ => 1,
        };
        self.last_click = Some((now, pos.x, pos.y, count));
        count
    }

    pub(in crate::app) fn mouse_down(&mut self, pos: Position, mods: KeyModifiers) {
        // UE-283: clicking an inactive split pane focuses that group.
        if self.palette.is_none()
            && self.split_layout.group_count() > 1
            && self.split_focus_at(pos.x, pos.y)
        {
            return;
        }
        let l = self.layout.clone();
        // Click on a dockable terminal window focuses it (topmost wins).
        if let Some(id) = self
            .dock
            .windows
            .iter()
            .rev()
            .find(|w| w.rect.contains(pos))
            .map(|w| w.id)
        {
            self.focus_terminal(id);
            return;
        }
        // The touch toolbar works on top of everything (it is how you press
        // Esc or arrows in a dialog or palette on a phone).
        if let Some((_, tool)) = l.toolbar.iter().find(|(r, _)| r.contains(pos)) {
            self.run_tool(*tool);
            return;
        }
        if let Some(d) = &self.dialog {
            let _ = d;
            if let Some((_, i)) = l.dialog_buttons.iter().find(|(r, _)| r.contains(pos)) {
                self.dialog_choose(*i);
            }
            return;
        }
        if self.palette.is_some() {
            if l.palette_list.contains(pos) {
                let row = (pos.y - l.palette_list.y) as usize;
                if let Some(p) = &mut self.palette {
                    let i = p.scroll + row;
                    if i < p.filtered.len() {
                        p.selected = i;
                        self.palette_accept();
                    }
                }
            } else {
                if let Some(t) = self.palette.as_mut().and_then(|p| p.restore_theme.take()) {
                    self.set_theme(&t);
                }
                self.palette = None;
            }
            return;
        }
        // Tapping outside the explorer drawer closes it.
        if l.drawer.width > 0
            && !l.drawer.contains(pos)
            && !l.click_items.iter().any(|(r, _)| r.contains(pos))
        {
            self.show_sidebar = false;
            if self.focus == Focus::Explorer && !self.editors.is_empty() {
                self.focus = Focus::Editor;
            }
            return;
        }
        if l.agent_panel.contains(pos) {
            if let Some((_, t)) = l.agent_targets.iter().find(|(r, _)| r.contains(pos)) {
                self.agent_selection = None;
                self.agent_selection_text = String::new();
                self.agent_target(t.clone());
                return;
            }
            self.focus = Focus::Agent;
            if l.agent_body.contains(pos) && l.agent_body.height > 0 {
                // Drag across the transcript to select text.
                let p = self.agent_body_point(pos);
                self.agent_selection = Some(AgentSelection { start: p, end: p });
                self.agent_selection_text = String::new();
                self.drag = Some(Drag::AgentSelection);
                return;
            }
            if l.agent_input.contains(pos) {
                // Tap in the input: move the caret to the end (simple and predictable on touch).
                self.agent.cursor = self.agent.input.chars().count();
            }
            return;
        }
        if self.search.visible && l.search_box.contains(pos) {
            if l.search_scrollbar.contains(pos) {
                self.drag = Some(Drag::SearchScrollbar);
                self.search_scroll_to(pos.y);
                return;
            }
            if let Some((_, b)) = l.search_buttons.iter().find(|(r, _)| r.contains(pos)) {
                self.search_button(*b);
                return;
            }
            if let Some((_, f)) = l.search_fields.iter().find(|(r, _)| r.contains(pos)) {
                self.focus = Focus::Search;
                self.search.field = match f {
                    0 => SearchField::Query,
                    1 => SearchField::Replace,
                    2 => SearchField::Root,
                    3 => SearchField::Dirs,
                    5 => SearchField::Limit,
                    _ => SearchField::Filter,
                };
                self.update_search();
                return;
            }
            if let Some((_, (fi, mi))) = l.search_replace_hits.iter().find(|(r, _)| r.contains(pos))
            {
                self.search_replace_one(*fi, *mi);
                return;
            }
            if let Some((_, fi)) = l.search_files.iter().find(|(r, _)| r.contains(pos)) {
                self.toggle_search_file(*fi);
                return;
            }
            if let Some((_, (fi, mi))) = l.search_hits.iter().find(|(r, _)| r.contains(pos)) {
                self.open_search_hit(*fi, *mi);
                return;
            }
            self.focus = Focus::Search;
            self.update_search();
            return;
        }
        if l.title_search.contains(pos) {
            self.run(Command::QuickOpen);
            return;
        }
        if let Some((_, cmd)) = l.click_items.iter().find(|(r, _)| r.contains(pos)) {
            self.run(*cmd);
            return;
        }
        if let Some((_, b)) = l.find_buttons.iter().find(|(r, _)| r.contains(pos)) {
            match b {
                0 => self.find.case_sensitive = !self.find.case_sensitive,
                1 => self.find.whole_word = !self.find.whole_word,
                2 => self.find.regex = !self.find.regex,
                3 => {
                    self.update_find();
                    self.find_jump(false, false);
                }
                4 => {
                    self.update_find();
                    self.find_jump(true, false);
                }
                5 => {
                    self.find.visible = false;
                    self.focus = Focus::Editor;
                }
                6 => self.replace_one(),
                7 => self.replace_all(),
                8 => self.find.show_replace = !self.find.show_replace,
                _ => {}
            }
            self.update_find();
            return;
        }
        if l.find_box.contains(pos) {
            self.focus = Focus::Find;
            self.find.on_replace = self.find.show_replace && pos.y > l.find_box.y + 1;
            return;
        }
        for (r, close, i) in &l.tabs {
            if close.contains(pos) {
                self.request_close(PendingClose::Tab(*i));
                return;
            }
            if r.contains(pos) {
                self.active = *i;
                self.focus = Focus::Editor;
                return;
            }
        }
        if l.sidebar_scrollbar.contains(pos) {
            self.drag = Some(Drag::ExplorerScrollbar);
            self.explorer_scroll_to(pos.y);
            return;
        }
        if l.sidebar.width > 0
            && pos.x == l.sidebar.x + l.sidebar.width - 1
            && l.sidebar.contains(pos)
        {
            self.drag = Some(Drag::SidebarResize);
            return;
        }
        if l.sidebar_list.contains(pos) {
            self.focus = Focus::Explorer;
            let i = self.explorer.scroll + (pos.y - l.sidebar_list.y) as usize;
            if let Some(clicked) = self.explorer.entries.get(i) {
                let was_directory = clicked.is_dir;
                self.explorer.selected = i;
                self.activate_explorer_entry();
                if !was_directory {
                    self.focus = Focus::Editor;
                }
            }
            return;
        }
        if l.sidebar.contains(pos) {
            self.focus = Focus::Explorer;
            return;
        }
        if l.scrollbar.contains(pos) {
            self.drag = Some(Drag::Scrollbar);
            self.mouse_drag(pos);
            return;
        }
        if l.minimap.contains(pos) {
            self.drag = Some(Drag::Minimap);
            self.mouse_drag(pos);
            return;
        }
        if l.text.contains(pos) || l.gutter.contains(pos) {
            self.focus = Focus::Editor;
            if self
                .editor()
                .is_some_and(|e| matches!(e.doc.preview, Some(crate::document::Preview::Image(_))))
            {
                return;
            }
            let count = self.click_count(pos);
            let in_gutter = l.gutter.contains(pos);
            let Some(idx) = self.idx_at(pos) else { return };
            let shift = mods.contains(KeyModifiers::SHIFT) || self.mods.shift.on();
            let alt = mods.contains(KeyModifiers::ALT) || self.mods.alt.on();
            let point = self.point_at(pos);
            self.mods.spend();
            let Some(e) = self.editor_mut() else { return };
            if alt && !in_gutter {
                // Alt+click / Alt+drag (or a tap in box mode): box selection
                // from the existing box anchor, or from the caret.
                if let Some((line, col)) = point {
                    let _ = (shift, count);
                    let (al, ac) = match e.block {
                        Some(b) => (b.anchor_line, b.anchor_col),
                        None => (e.cursor().0, e.cursor_display_col()),
                    };
                    e.box_to(al, ac, line, col);
                }
                self.drag = Some(Drag::Box);
                return;
            }
            e.box_clear();
            if in_gutter {
                let (line, _) = e.doc.pos(idx);
                let start = e.doc.line_start(line);
                let end = if line + 1 < e.doc.len_lines() {
                    e.doc.line_start(line + 1)
                } else {
                    e.doc.rope.len_chars()
                };
                e.sel = Selection::new(start, end);
            } else {
                match count {
                    2 => e.select_word_at(idx),
                    3 => {
                        e.sel = Selection::caret(idx);
                        e.select_line();
                    }
                    _ => {
                        e.sel = if shift {
                            Selection::new(e.sel.anchor, idx)
                        } else {
                            Selection::caret(idx)
                        };
                    }
                }
            }
            // Mouse placement and keyboard movement share the same caret
            // model. Reset the remembered vertical column just as move_to()
            // does, and keep the resulting caret visible immediately.
            e.preferred_col = None;
            e.scroll_into_view();
            self.drag = Some(Drag::Text);
        }
    }

    pub(in crate::app) fn mouse_drag(&mut self, pos: Position) {
        let l = self.layout.clone();
        match self.drag {
            Some(Drag::Text) => {
                // Auto-scroll when dragging past the edges.
                if let Some(e) = self.editor_mut() {
                    if pos.y < l.text.y {
                        e.scroll_by(-1);
                    } else if pos.y >= l.text.y + l.text.height {
                        e.scroll_by(1);
                    }
                }
                let clamped = Position::new(
                    pos.x
                        .clamp(l.text.x, l.text.x + l.text.width.saturating_sub(1)),
                    pos.y
                        .clamp(l.text.y, l.text.y + l.text.height.saturating_sub(1)),
                );
                if let Some(idx) = self.idx_at(clamped)
                    && let Some(e) = self.editor_mut()
                {
                    e.sel = Selection::new(e.sel.anchor, idx);
                    e.preferred_col = None;
                }
            }
            Some(Drag::Box) => {
                let clamped = Position::new(
                    pos.x
                        .clamp(l.text.x, l.text.x + l.text.width.saturating_sub(1)),
                    pos.y
                        .clamp(l.text.y, l.text.y + l.text.height.saturating_sub(1)),
                );
                if let Some((line, col)) = self.point_at(clamped)
                    && let Some(e) = self.editor_mut()
                    && let Some(b) = e.block
                {
                    e.box_to(b.anchor_line, b.anchor_col, line, col);
                }
            }
            Some(Drag::Scrollbar) | Some(Drag::Minimap) => {
                let area = if self.drag == Some(Drag::Scrollbar) {
                    l.scrollbar
                } else {
                    l.minimap
                };
                if let Some(e) = self.editor_mut() {
                    let total = e.doc.len_lines();
                    let rel = (pos.y.saturating_sub(area.y)) as f32 / area.height.max(1) as f32;
                    let target = (rel * total as f32) as usize;
                    let half = e.view_height / 2;
                    e.scroll_to_line(target.saturating_sub(half));
                }
            }
            Some(Drag::SearchScrollbar) => self.search_scroll_to(pos.y),
            Some(Drag::ExplorerScrollbar) => self.explorer_scroll_to(pos.y),
            Some(Drag::AgentSelection) => {
                let body = l.agent_body;
                if body.width > 2 && body.height > 0 {
                    let y = pos.y.clamp(body.y, body.y + body.height - 1);
                    let x = pos.x.clamp(
                        body.x + 1,
                        (body.x + body.width.saturating_sub(2)).max(body.x + 1),
                    );
                    let p = self.agent_body_point(Position::new(x, y));
                    if let Some(sel) = self.agent_selection.as_mut() {
                        sel.end = p;
                        self.agent_selection_text = String::new();
                    }
                }
            }
            Some(Drag::SidebarResize) => {
                self.sidebar_width = pos.x.saturating_sub(l.sidebar.x).clamp(16, 80);
            }
            None => {}
        }
    }

    /// (line, display column) under a screen position; the column may lie
    /// past the end of the line (virtual space, for box selection).
    pub(in crate::app) fn point_at(&self, pos: Position) -> Option<(usize, usize)> {
        let l = &self.layout;
        let e = self.editor()?;
        let raw_row = pos.y.checked_sub(l.text.y)? as usize;
        if raw_row < l.sticky_lines.len() {
            return Some((l.sticky_lines[raw_row], 0));
        }
        let row = raw_row - l.sticky_lines.len();
        let x = pos.x.saturating_sub(l.text.x) as usize + e.scroll_col;
        let hidden = self.folded_hidden_lines();
        let rows: Vec<_> = e
            .visual_rows(row + 1 + hidden.len())
            .into_iter()
            .filter(|r| !hidden.contains(&r.0))
            .collect();
        let &(line, _, seg, _) = rows.get(row).or(rows.last())?;
        Some((line, seg.dstart + x.saturating_sub(seg.indent)))
    }

    /// Document char index under a screen position in the text area.
    pub(in crate::app) fn idx_at(&self, pos: Position) -> Option<usize> {
        let l = &self.layout;
        let e = self.editor()?;
        let raw_row = pos.y.checked_sub(l.text.y)? as usize;
        if raw_row < l.sticky_lines.len() {
            let line = l.sticky_lines[raw_row];
            return Some(e.doc.idx(line, 0));
        }
        let row = raw_row - l.sticky_lines.len();
        let x = pos.x.saturating_sub(l.text.x) as usize + e.scroll_col;
        let hidden = self.folded_hidden_lines();
        let rows: Vec<_> = e
            .visual_rows(row + 1 + hidden.len())
            .into_iter()
            .filter(|r| !hidden.contains(&r.0))
            .collect();
        // Below the last line: end of document.
        let Some(&(line, _, seg, last)) = rows.get(row) else {
            return Some(e.doc.rope.len_chars());
        };
        let col = e.col_at_x(line, &seg, last, x);
        Some(e.doc.idx(line, col))
    }
}
