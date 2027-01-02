//! App methods: ui state (split from app.rs by cohesion).

use super::*;

impl App {
    pub fn toast(&mut self, text: impl Into<String>, kind: ToastKind) {
        self.toasts.push(Toast {
            text: text.into(),
            kind,
            at: Instant::now(),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn set_theme(&mut self, name: &str) {
        if let Some(t) = theme::load(name) {
            self.theme = t;
            for e in &mut self.editors {
                e.hl.invalidate_all();
            }
        }
    }

    /// UE-348: paint a contributed extension theme's workbench colors
    /// onto the live palette (both surfaces share `self.theme`).
    pub(in crate::app) fn extension_theme_apply(&mut self) {
        self.extensions_scan();
        let themes = self.extension_registry.applied_themes();
        let Some((ext, theme)) = themes.first() else {
            self.toast(
                "No contributed themes — install an extension with contributes.themes",
                ToastKind::Info,
            );
            return;
        };
        let (ext, label, rel) = (ext.to_string(), theme.label.clone(), theme.path.clone());
        // Theme path is relative to the extension root; find the file
        // under either extension search dir.
        let mut text = None;
        for base in [
            self.explorer.root.join(".termed/extensions"),
            crate::config::config_dir().join("extensions"),
        ] {
            if let Ok(entries) = std::fs::read_dir(&base) {
                for entry in entries.flatten() {
                    if let Ok(found) = std::fs::read_to_string(entry.path().join(&rel)) {
                        text = Some(found);
                        break;
                    }
                }
            }
            if text.is_some() {
                break;
            }
        }
        let Some(text) = text else {
            self.toast(
                format!("Theme file {rel} not found under extensions"),
                ToastKind::Error,
            );
            return;
        };
        let colors = match crate::core::extensions::parse_contributed_theme(&text) {
            Ok(colors) => colors,
            Err(e) => {
                self.toast(format!("Theme parse failed: {e}"), ToastKind::Error);
                return;
            }
        };
        fn rgb(hex: &str) -> Option<ratatui::style::Color> {
            let h = hex.trim_start_matches('#');
            if h.len() < 6 {
                return None;
            }
            let r = u8::from_str_radix(&h[0..2], 16).ok()?;
            let g = u8::from_str_radix(&h[2..4], 16).ok()?;
            let b = u8::from_str_radix(&h[4..6], 16).ok()?;
            Some(ratatui::style::Color::Rgb(r, g, b))
        }
        let pal = &mut self.theme.palette;
        let mut applied = 0usize;
        let mut set = |slot: &mut ratatui::style::Color, key: &str| {
            if let Some(color) = colors.color(key).and_then(rgb) {
                *slot = color;
                applied += 1;
            }
        };
        set(&mut pal.bg, "editor.background");
        set(&mut pal.fg, "editor.foreground");
        set(&mut pal.selection, "editor.selectionBackground");
        set(&mut pal.line_highlight, "editor.lineHighlightBackground");
        set(&mut pal.gutter_fg, "editorLineNumber.foreground");
        set(
            &mut pal.gutter_fg_active,
            "editorLineNumber.activeForeground",
        );
        set(&mut pal.sidebar_bg, "sideBar.background");
        set(&mut pal.sidebar_fg, "sideBar.foreground");
        set(&mut pal.accent, "focusBorder");
        set(&mut pal.status_bg, "statusBar.background");
        set(&mut pal.status_fg, "statusBar.foreground");
        set(&mut pal.tab_active_bg, "tab.activeBackground");
        set(&mut pal.tab_inactive_bg, "tab.inactiveBackground");
        set(&mut pal.border, "panel.border");
        set(&mut pal.error, "editorError.foreground");
        set(&mut pal.warning, "editorWarning.foreground");
        // UE-348: syntax token colors painted, not just workbench keys.
        applied += crate::theme::apply_token_colors(&mut self.theme, &colors.token_foregrounds);
        self.theme.name = format!("{label} ({ext})");
        self.toast(
            format!("Applied contributed theme {label}: {applied} color(s) painted"),
            ToastKind::Success,
        );
    }

    pub(in crate::app) fn keybindings_path(&self) -> PathBuf {
        crate::config::config_dir().join("keybindings.txt")
    }

    pub(in crate::app) fn keybindings_reload(&mut self, announce: bool) {
        let (bindings, mut errors) = crate::core::keybindings::load_file(&self.keybindings_path());
        let known: Vec<&str> = crate::core::registry::registry()
            .iter()
            .map(|e| e.id)
            .collect();
        errors.extend(crate::core::keybindings::conflicts(&bindings, &known));
        let n = bindings.len();
        self.user_keybindings = bindings;
        self.keybinding_errors = errors;
        if announce {
            if self.keybinding_errors.is_empty() {
                self.toast(
                    format!("User keybindings loaded: {n} binding(s)"),
                    ToastKind::Success,
                );
            } else {
                self.toast(
                    format!(
                        "{n} binding(s) loaded, {} problem(s): {}",
                        self.keybinding_errors.len(),
                        self.keybinding_errors[0]
                    ),
                    ToastKind::Error,
                );
            }
        }
    }

    pub(in crate::app) fn keybindings_list(&mut self) {
        if self.user_keybindings.is_empty() && self.keybinding_errors.is_empty() {
            self.keybindings_reload(false);
        }
        let mut rows: Vec<(String, String, String)> = self
            .user_keybindings
            .iter()
            .map(|b| {
                (
                    format!("{}  →  {}", b.keys, b.command_id),
                    format!("line {}", b.line),
                    b.command_id.clone(),
                )
            })
            .collect();
        for e in &self.keybinding_errors {
            rows.push((format!("⚠ {e}"), String::new(), String::new()));
        }
        if rows.is_empty() {
            rows.push((
                "No user keybindings — open the keybindings file to add some".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::Keybindings, rows);
    }

    pub(in crate::app) fn split_summary(&self) -> String {
        format!(
            "Editor groups: {} (active #{}, layout {})",
            self.split_layout.group_count(),
            self.split_layout.active_group,
            self.split_layout.serialize()
        )
    }

    pub(in crate::app) fn split_editor(&mut self, dir: crate::core::splits::SplitDirection) {
        let group = self.split_layout.split_active(dir);
        self.split_group_editors.retain(|(g, _)| *g != group);
        self.split_group_editors.push((group, self.active));
        self.toast(
            format!(
                "Split into group #{group} — {} group(s); Focus Next cycles groups",
                self.split_layout.group_count()
            ),
            ToastKind::Success,
        );
    }

    pub(in crate::app) fn split_close(&mut self) {
        let closing = self.split_layout.active_group;
        if self.split_layout.close_active() {
            self.split_group_editors.retain(|(g, _)| *g != closing);
            self.split_activate_group_editor();
            self.toast(self.split_summary(), ToastKind::Info);
        } else {
            self.toast("Only one editor group", ToastKind::Info);
        }
    }

    pub(in crate::app) fn split_focus_next(&mut self) {
        // Remember where the current group points before moving.
        let cur = self.split_layout.active_group;
        self.split_group_editors.retain(|(g, _)| *g != cur);
        self.split_group_editors.push((cur, self.active));
        let group = self.split_layout.focus_next();
        self.split_activate_group_editor();
        self.toast(format!("Editor group #{group} focused"), ToastKind::Info);
    }

    pub(in crate::app) fn split_activate_group_editor(&mut self) {
        let group = self.split_layout.active_group;
        if let Some((_, idx)) = self
            .split_group_editors
            .iter()
            .find(|(g, _)| *g == group)
            .copied()
            && idx < self.editors.len()
        {
            self.active = idx;
            self.focus = Focus::Editor;
            if let Some(e) = self.editor_mut() {
                e.scroll_into_view();
            }
        }
    }

    pub(in crate::app) fn load_data_table(&mut self) -> bool {
        let Some(e) = self.editor() else {
            self.toast("Open a CSV/TSV/JSONL file first", ToastKind::Info);
            return false;
        };
        let text = e.doc.rope.to_string();
        let name = e.doc.name();
        let lower = name.to_lowercase();
        let table = if lower.ends_with(".jsonl") || lower.ends_with(".ndjson") {
            match crate::core::data_view::parse_jsonl(&text) {
                Ok(t) => t,
                Err(err) => {
                    self.toast(err, ToastKind::Error);
                    return false;
                }
            }
        } else {
            let delim = crate::core::data_view::infer_delimiter(&text);
            crate::core::data_view::parse_delimited(&text, delim)
        };
        if table.headers.is_empty() {
            self.toast("No tabular data in this file", ToastKind::Info);
            return false;
        }
        self.data_table_source = name;
        self.data_table = Some(table);
        true
    }

    pub(in crate::app) fn data_table_view(&mut self) {
        if !self.load_data_table() {
            return;
        }
        let Some(table) = &self.data_table else {
            return;
        };
        let (rows_n, cols_n) = table.shape();
        let mut rows = vec![(
            format!(
                "▦ {} — {rows_n} row(s) × {cols_n} column(s)",
                self.data_table_source
            ),
            "Sort via View: Sort Data Table by Column".into(),
            String::new(),
        )];
        for line in table.render(200).lines() {
            rows.push((line.to_string(), String::new(), String::new()));
        }
        for (i, h) in table.headers.iter().enumerate() {
            rows.push((
                table.column_stats(i).summary(h),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::Info, rows);
    }

    pub(in crate::app) fn data_table_columns(&mut self) {
        if self.data_table.is_none() && !self.load_data_table() {
            return;
        }
        let Some(table) = &self.data_table else {
            return;
        };
        let rows = table
            .headers
            .iter()
            .enumerate()
            .map(|(i, h)| {
                (
                    format!("Sort by {h}"),
                    table.column_stats(i).summary(h),
                    i.to_string(),
                )
            })
            .collect();
        self.open_list(ListKind::DataColumns, rows);
    }

    // ---- UE round 3 helpers (UE-41..UE-60) ----

    /// UE-44/45: move the active tab one slot; the active editor follows.
    pub(in crate::app) fn move_tab(&mut self, right: bool) {
        if self.editors.len() < 2 {
            self.toast("Only one editor open", ToastKind::Info);
            return;
        }
        let from = self.active.min(self.editors.len() - 1);
        let to = if right {
            if from + 1 >= self.editors.len() {
                self.toast("Already the rightmost editor", ToastKind::Info);
                return;
            }
            from + 1
        } else {
            if from == 0 {
                self.toast("Already the leftmost editor", ToastKind::Info);
                return;
            }
            from - 1
        };
        self.editors.swap(from, to);
        self.active = to;
        let name = self.editors[to].doc.name();
        self.toast(
            format!(
                "Moved {name} to position {} of {}",
                to + 1,
                self.editors.len()
            ),
            ToastKind::Info,
        );
    }
}
