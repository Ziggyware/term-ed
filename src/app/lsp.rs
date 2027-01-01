//! App methods: lsp (split from app.rs by cohesion).

use super::*;

impl App {
    /// Jump to the definition: language server first, built-in fallback.
    pub(in crate::app) fn goto_definition(&mut self) {
        let Some(word) = self.symbol_under_caret() else {
            self.toast("Put the cursor on a name first", ToastKind::Info);
            return;
        };
        if self.lsp_navigate("textDocument/definition", &word.text) {
            return;
        }
        self.goto_definition_fallback(&word.text);
    }

    pub(crate) fn goto_definition_fallback(&mut self, word_text: &str) {
        let word = crate::code_intel::Word {
            text: word_text.to_string(),
            start: 0,
            end: word_text.chars().count(),
            kind: crate::code_intel::SymbolKind::Variable,
        };
        let Some(e) = self.editor() else { return };
        let text = e.doc.rope.to_string();
        let defs = crate::code_intel::definitions(&text, &word.text);
        let Some(def) = defs.first().cloned() else {
            // Fall back to the project so cross-file symbols still resolve.
            self.find_references(true);
            return;
        };
        let at = e.doc.idx(def.line, def.col);
        if let Some(e) = self.editor_mut() {
            e.sel = Selection::caret(at);
            e.center_on_cursor();
            e.scroll_into_view();
        }
        self.toast(
            format!("Definition of {} on line {}", word.text, def.line + 1),
            ToastKind::Success,
        );
        self.focus = Focus::Editor;
    }

    /// Ask for the new name, then apply it as one undoable edit.
    pub(in crate::app) fn rename_symbol(&mut self) {
        let Some(word) = self.symbol_under_caret() else {
            self.toast("Put the cursor on a name first", ToastKind::Info);
            return;
        };
        let line = self.editor().map(|e| e.cursor().0).unwrap_or(0);
        self.management.edit = Some(Edit {
            title: format!("Rename `{}`", word.text),
            hint: "Every occurrence in the open buffer changes as one undo step".into(),
            value: word.text.clone(),
            secret: false,
            target: crate::management::EditTarget::RenameSymbol {
                word: word.text.clone(),
                line,
            },
        });
        self.open_palette(PaletteMode::Input);
        // UE-349: server placeholder prefills/validates asynchronously.
        self.lsp_prepare_rename(&word.text);
    }

    /// Apply a rename produced by `code_intel::rename`. Refuses rather than
    /// guessing when the picture is ambiguous (see `code_intel`).
    pub(crate) fn apply_rename(
        &mut self,
        word: &str,
        new_name: &str,
        _line: usize,
    ) -> anyhow::Result<()> {
        if self.lsp_rename(new_name) {
            return Ok(());
        }
        let Some(e) = self.editor() else {
            anyhow::bail!("No buffer to rename in");
        };
        let text = e.doc.rope.to_string();
        // Prefer the word under the caret; fall back to the first occurrence so
        // a rename still works if the cursor moved while the prompt was open.
        let Some(w) = crate::code_intel::word_at(&e.doc.line_str(e.cursor().0), e.cursor().1)
            .filter(|w| w.text == word)
            .or_else(|| {
                crate::code_intel::occurrences(&text, word)
                    .first()
                    .map(|o| crate::code_intel::Word {
                        text: word.to_string(),
                        start: o.col,
                        end: o.col + word.chars().count(),
                        kind: o.kind,
                    })
            })
        else {
            anyhow::bail!("`{word}` is gone; nothing to rename");
        };
        let path = e
            .doc
            .path
            .clone()
            .unwrap_or_else(|| PathBuf::from("buffer"));
        // Move the one materialization into the buffers list and borrow
        // it back for the rewrite below — no second full-text copy.
        let buffers = vec![(path, text)];
        let text = &buffers[0].1;
        let edits = match crate::code_intel::rename(&w, new_name, &buffers) {
            Ok(edits) => edits,
            Err(crate::code_intel::Refusal(why)) => anyhow::bail!("{why}"),
        };

        // Rewrite line by line: `occurrences` gives exact character columns for
        // this buffer, so nothing can drift the way accumulating offsets would.
        let touched: std::collections::BTreeSet<usize> = edits.iter().map(|e| e.line).collect();
        let out: String = text
            .split('\n')
            .enumerate()
            .map(|(i, line)| {
                if !touched.contains(&i) {
                    return line.to_string();
                }
                let mut chars: Vec<char> = line.chars().collect();
                let mut hits: Vec<(usize, usize)> = crate::code_intel::occurrences(line, word)
                    .into_iter()
                    .map(|o| (o.col, o.col + word.chars().count()))
                    .collect();
                hits.sort_unstable();
                for (start, end) in hits.into_iter().rev() {
                    chars.splice(start..end, new_name.chars());
                }
                chars.into_iter().collect()
            })
            .collect::<Vec<_>>()
            .join("\n");

        if let Some(e) = self.editor_mut() {
            e.replace_document(&out);
        }
        self.toast(
            format!("Renamed {word} to {new_name} ({} change(s))", edits.len()),
            ToastKind::Success,
        );
        Ok(())
    }

    /// UE-77: append the active file's diagnostics to the agent input
    /// (file:line:col severity message), then focus the panel. Nothing
    /// is sent — the user still types the question and presses Enter.
    pub(in crate::app) fn send_diagnostics_to_agent(&mut self) {
        let Some(e) = self.editor() else {
            self.toast("Open a file first", ToastKind::Info);
            return;
        };
        let Some(path) = e.doc.path.clone() else {
            self.toast(
                "Save the file first — diagnostics are per path",
                ToastKind::Info,
            );
            return;
        };
        let diags = self.lsp.diagnostics_for(&path).to_vec();
        if diags.is_empty() {
            self.toast("No diagnostics in this file", ToastKind::Info);
            return;
        }
        let rel = crate::search::relative(&self.explorer.root, &path);
        let mut block = format!("Diagnostics in {rel} ({}):\n", diags.len());
        for d in &diags {
            let label = match d.severity {
                1 => "ERROR",
                2 => "WARN",
                3 => "INFO",
                _ => "HINT",
            };
            block.push_str(&format!(
                "- {label} {}:{}:{} {}{}\n",
                rel,
                d.line + 1,
                d.col + 1,
                d.message.lines().next().unwrap_or(""),
                if d.source.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", d.source)
                }
            ));
        }
        if !self.agent.input.is_empty() && !self.agent.input.ends_with('\n') {
            self.agent.input.push('\n');
        }
        self.agent.input.push_str(&block);
        self.agent.cursor = self.agent.input.chars().count();
        self.show_agent = true;
        self.agent_expanded = false;
        self.focus = Focus::Agent;
        self.toast(
            format!(
                "{} diagnostic(s) added to agent input — type your question",
                diags.len()
            ),
            ToastKind::Success,
        );
    }

    /// UE-86: copy the active file's diagnostics (same lines UE-77
    /// sends to the agent) to the clipboard.
    pub(in crate::app) fn copy_diagnostics(&mut self) {
        let Some(e) = self.editor() else {
            self.toast("Open a file first", ToastKind::Info);
            return;
        };
        let Some(path) = e.doc.path.clone() else {
            self.toast(
                "Save the file first — diagnostics are per path",
                ToastKind::Info,
            );
            return;
        };
        let diags = self.lsp.diagnostics_for(&path).to_vec();
        if diags.is_empty() {
            self.toast("No diagnostics in this file", ToastKind::Info);
            return;
        }
        let rel = crate::search::relative(&self.explorer.root, &path);
        let mut out = String::new();
        for d in &diags {
            let label = match d.severity {
                1 => "ERROR",
                2 => "WARN",
                3 => "INFO",
                _ => "HINT",
            };
            out.push_str(&format!(
                "{rel}:{}:{} {label} {}{}\n",
                d.line + 1,
                d.col + 1,
                d.message.lines().next().unwrap_or(""),
                if d.source.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", d.source)
                }
            ));
        }
        let n = diags.len();
        self.clipboard.set(out, false);
        self.toast(format!("Copied {n} diagnostic(s)"), ToastKind::Success);
    }

    /// UE-87/88/89/100: flip a real IntelliSense preference, persist it,
    /// and say so — the same shape as UE-57/78.
    pub(in crate::app) fn toggle_intellisense_pref(
        &mut self,
        label: &str,
        field: fn(&mut crate::config::IntellisenseConfig) -> &mut bool,
    ) {
        let slot = field(&mut self.preferences.intellisense);
        *slot = !*slot;
        let on = *slot;
        let prefs = self.preferences.clone();
        match self.save_preferences(prefs) {
            Ok(()) => self.toast(
                format!("{label} {}", if on { "on" } else { "off" }),
                ToastKind::Info,
            ),
            Err(e) => self.toast(
                format!(
                    "{label} {} (not saved: {e:#})",
                    if on { "on" } else { "off" }
                ),
                ToastKind::Error,
            ),
        }
    }

    /// UE-106: flip the ghost-completions preference. It lives in
    /// `LudicrousConfig` (L-17 Pair-Programmer Telepathy), not in the
    /// IntelliSense struct `toggle_intellisense_pref` handles, so it
    /// gets the same flip-persist-toast shape here; `App::ludicrous`
    /// refuses L-17 while it is off.
    pub(in crate::app) fn toggle_ghost_completions(&mut self) {
        self.preferences.ludicrous.ghost_completions =
            !self.preferences.ludicrous.ghost_completions;
        let on = self.preferences.ludicrous.ghost_completions;
        let prefs = self.preferences.clone();
        match self.save_preferences(prefs) {
            Ok(()) => self.toast(
                format!("Ghost completions {}", if on { "on" } else { "off" }),
                ToastKind::Info,
            ),
            Err(e) => self.toast(
                format!(
                    "Ghost completions {} (not saved: {e:#})",
                    if on { "on" } else { "off" }
                ),
                ToastKind::Error,
            ),
        }
    }
}
