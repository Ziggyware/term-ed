//! App methods: explorer (split from app.rs by cohesion).

use super::*;

impl App {
    pub fn open_file(&mut self, path: &Path) {
        let path = search::absolute_path(path);
        if crate::credentials::is_private_path(&path) {
            self.toast(
                "Credential files are private and unavailable to the editor and agent",
                ToastKind::Error,
            );
            return;
        }
        if let Some(i) = self
            .editors
            .iter()
            .position(|e| e.doc.path.as_deref() == Some(&path))
        {
            // An explicit reopen refreshes a cached binary preview. Ordinary
            // text buffers retain their unsaved changes and undo history.
            if self.editors[i].doc.is_read_only() {
                match Editor::open(path.clone()) {
                    Ok(editor) => self.editors[i] = editor,
                    Err(error) => {
                        self.toast(
                            format!("Cannot refresh preview: {error:#}"),
                            ToastKind::Error,
                        );
                        return;
                    }
                }
            }
            self.active = i;
        } else if path.is_dir() {
            return;
        } else {
            match Editor::open(path.clone()) {
                Ok(e) => {
                    self.editors.push(e);
                    self.active = self.editors.len() - 1;
                }
                Err(err) => {
                    self.toast(
                        format!("Cannot open {}: {err:#}", path.display()),
                        ToastKind::Error,
                    );
                    return;
                }
            }
        }
        self.focus = Focus::Editor;
        let rel = crate::search::relative(&self.explorer.root, &path);
        self.recent_files.retain(|f| f != &rel);
        self.recent_files.insert(0, rel);
        self.recent_files.truncate(20);
        self.explorer.reveal(&path);
        self.lsp_did_open(&path);
        self.plugins
            .broadcast("open", json!({ "path": path.to_string_lossy() }));
    }

    pub(in crate::app) fn explorer_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Up => self.explorer.move_selection(-1),
            KeyCode::Down => self.explorer.move_selection(1),
            KeyCode::PageUp => self
                .explorer
                .move_selection(-(self.layout.sidebar_list.height.max(1) as isize)),
            KeyCode::PageDown => self
                .explorer
                .move_selection(self.layout.sidebar_list.height.max(1) as isize),
            KeyCode::Home => self.explorer.selected = 0,
            KeyCode::End => self.explorer.selected = self.explorer.entries.len().saturating_sub(1),
            KeyCode::Right => self.explorer.expand(),
            KeyCode::Left => self.explorer.collapse(),
            KeyCode::Enter | KeyCode::Char(' ') => self.activate_explorer_entry(),
            KeyCode::Esc | KeyCode::Tab if !self.editors.is_empty() => {
                self.focus = Focus::Editor;
            }
            _ => {}
        }
        self.explorer
            .ensure_visible(self.layout.sidebar_list.height as usize);
        let errors = std::mem::take(&mut self.explorer.errors);
        for error in errors {
            self.toast(error, ToastKind::Error);
        }
    }

    pub(in crate::app) fn activate_explorer_entry(&mut self) {
        if let Some(e) = self.explorer.selected_entry().cloned() {
            if e.is_dir {
                self.explorer.toggle(self.explorer.selected);
                let errors = std::mem::take(&mut self.explorer.errors);
                for error in errors {
                    self.toast(error, ToastKind::Error);
                }
            } else {
                self.open_file(&e.path);
                if self.compact {
                    // The drawer gets out of the way once a file is picked.
                    self.show_sidebar = false;
                }
            }
        }
    }

    pub(in crate::app) fn remote_open_file(&mut self, alias: &str, path: &str) {
        let host = self.remote_resolve(alias);
        let options = crate::core::remote::SshOptions::default();
        let argv = crate::core::remote::read_file_argv(&host, &options, path);
        // Download into a local cache file via the job runner, then open.
        let name = crate::core::remote::remote_basename(path);
        let cache = crate::config::config_dir()
            .join("remote-cache")
            .join(alias)
            .join(&name);
        self.toast(format!("Fetching {alias}:{path} …"), ToastKind::Info);
        self.job_runner
            .submit(format!("remote-open:{alias}:{path}"), move || {
                let text = run_argv_capture(&argv)?;
                if let Some(parent) = cache.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(&cache, &text).map_err(|e| e.to_string())?;
                Ok(cache.display().to_string())
            });
    }

    pub(in crate::app) fn keybindings_open_file(&mut self) {
        let path = self.keybindings_path();
        if !path.exists() {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(e) = std::fs::write(&path, crate::core::keybindings::template()) {
                self.toast(
                    format!("Cannot create keybindings file: {e}"),
                    ToastKind::Error,
                );
                return;
            }
        }
        self.open_file(&path);
    }

    pub(in crate::app) fn test_explorer_list(&mut self) {
        // UE-342: discovery off the UI thread; list what we have and
        // refresh in the background (poll_jobs installs results).
        if !self.tests_discovering {
            let files = self.cached_project_files(20_000).to_vec();
            let root = self.explorer.root.clone();
            self.tests_discovering = true;
            self.job_runner.submit("test-discovery", move || {
                let cases = crate::core::test_explorer::discover(&root, &files);
                Ok(cases
                    .iter()
                    .map(|t| {
                        format!(
                            "{}\t{}\t{}\t{}",
                            t.name.replace('\t', " "),
                            t.path,
                            t.line,
                            t.framework
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            });
        }
        if self.test_cases.is_empty() {
            self.toast(
                "Discovering tests in background — reopen Test Explorer shortly",
                ToastKind::Info,
            );
            return;
        }
        let rows = self
            .test_cases
            .iter()
            .enumerate()
            .map(|(i, t)| {
                (
                    format!("🧪 {}  {}:{}", t.name, t.path, t.line + 1),
                    format!("{} — Enter runs it in the terminal", t.framework),
                    i.to_string(),
                )
            })
            .collect();
        self.open_list(ListKind::Tests, rows);
    }

    pub(in crate::app) fn explorer_clip(&mut self, cut: bool) {
        let Some(entry) = self.explorer.selected_entry().cloned() else {
            self.toast("Select a file in the explorer first", ToastKind::Info);
            return;
        };
        if entry.path == self.explorer.root {
            self.toast("Cannot copy/cut the workspace root", ToastKind::Info);
            return;
        }
        self.toast(
            format!(
                "{} {} — paste in the target folder",
                if cut { "Cut" } else { "Copied" },
                entry.name
            ),
            ToastKind::Info,
        );
        self.explorer_clipboard = Some((entry.path, cut));
    }

    pub(in crate::app) fn explorer_paste(&mut self) {
        let Some((src, cut)) = self.explorer_clipboard.clone() else {
            self.toast("Nothing copied — copy or cut a file first", ToastKind::Info);
            return;
        };
        let dir = self.explorer_target_dir();
        if src.is_dir() && dir.starts_with(&src) {
            self.toast("Cannot paste a folder into itself", ToastKind::Error);
            return;
        }
        let Some(name) = src.file_name().map(|n| n.to_os_string()) else {
            self.toast("Invalid source path", ToastKind::Error);
            return;
        };
        let dest = unique_dest(&dir, &name);
        let result = if cut {
            std::fs::rename(&src, &dest)
                .or_else(|_| copy_recursive(&src, &dest).and_then(|()| remove_recursive(&src)))
        } else {
            copy_recursive(&src, &dest)
        };
        match result {
            Ok(()) => {
                if cut {
                    self.explorer_clipboard = None;
                }
                self.explorer.refresh();
                self.toast(format!("Pasted {}", dest.display()), ToastKind::Success);
            }
            Err(e) => self.toast(format!("Paste failed: {e}"), ToastKind::Error),
        }
    }

    pub(in crate::app) fn explorer_duplicate(&mut self) {
        let Some(entry) = self.explorer.selected_entry().cloned() else {
            self.toast("Select a file in the explorer first", ToastKind::Info);
            return;
        };
        let Some(parent) = entry.path.parent().map(Path::to_path_buf) else {
            return;
        };
        let Some(name) = entry.path.file_name().map(|n| n.to_os_string()) else {
            return;
        };
        let dest = unique_dest(&parent, &name);
        match copy_recursive(&entry.path, &dest) {
            Ok(()) => {
                self.explorer.refresh();
                self.toast(
                    format!("Duplicated to {}", dest.display()),
                    ToastKind::Success,
                );
            }
            Err(e) => self.toast(format!("Duplicate failed: {e}"), ToastKind::Error),
        }
    }

    // ================================================= UE round 12
    // Explorer file operations (UE-234..237), folding (UE-238) and
    // sticky scroll (UE-239). Logic lives in explorer/core::folding;
    // these are the shared App paths both surfaces reach via palette.

    pub(in crate::app) fn explorer_target_dir(&self) -> PathBuf {
        match self.explorer.selected_entry() {
            Some(e) if e.is_dir => e.path.clone(),
            Some(e) => e
                .path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| self.explorer.root.clone()),
            None => self.explorer.root.clone(),
        }
    }

    pub(in crate::app) fn explorer_prompt(&mut self, folder: bool) {
        let dir = self.explorer_target_dir();
        self.management.edit = Some(Edit {
            title: if folder {
                "New Folder".into()
            } else {
                "New File".into()
            },
            hint: format!("Created in {}", dir.display()),
            value: String::new(),
            secret: false,
            target: if folder {
                crate::management::EditTarget::ExplorerNewFolder { dir }
            } else {
                crate::management::EditTarget::ExplorerNewFile { dir }
            },
        });
        self.open_palette(PaletteMode::Input);
    }

    pub(in crate::app) fn explorer_rename_prompt(&mut self) {
        let Some(entry) = self.explorer.selected_entry().cloned() else {
            self.toast("Select a file in the explorer first", ToastKind::Info);
            return;
        };
        self.management.edit = Some(Edit {
            title: format!("Rename `{}`", entry.name),
            hint: "Open tabs pointing at it follow the rename".into(),
            value: entry.name.clone(),
            secret: false,
            target: crate::management::EditTarget::ExplorerRename { path: entry.path },
        });
        self.open_palette(PaletteMode::Input);
    }

    pub(in crate::app) fn explorer_delete_prompt(&mut self) {
        let Some(entry) = self.explorer.selected_entry().cloned() else {
            self.toast("Select a file in the explorer first", ToastKind::Info);
            return;
        };
        self.dialog = Some(Dialog {
            title: "Delete".into(),
            message: format!(
                "Delete `{}`{}? This cannot be undone.",
                entry.name,
                if entry.is_dir {
                    " and everything in it"
                } else {
                    ""
                }
            ),
            action: PendingClose::DeleteExplorer(entry.path),
            selected: 2,
        });
    }

    /// UE-234/235 apply path (management EditTarget).
    pub fn explorer_create(&mut self, dir: &Path, name: &str, folder: bool) {
        let result = if folder {
            self.explorer.create_folder(dir, name)
        } else {
            self.explorer.create_file(dir, name)
        };
        match result {
            Ok(path) => {
                self.toast(format!("Created {}", path.display()), ToastKind::Success);
                if !folder {
                    self.open_file(&path);
                }
            }
            Err(e) => self.toast(format!("Create failed: {e:#}"), ToastKind::Error),
        }
    }

    /// UE-236 apply path; open tabs follow the rename.
    pub fn explorer_rename(&mut self, path: &Path, name: &str) {
        match self.explorer.rename_entry(path, name) {
            Ok(new_path) => {
                for e in &mut self.editors {
                    if e.doc.path.as_deref() == Some(path) {
                        e.doc.path = Some(new_path.clone());
                    }
                }
                self.toast(
                    format!("Renamed to {}", new_path.display()),
                    ToastKind::Success,
                );
            }
            Err(e) => self.toast(format!("Rename failed: {e:#}"), ToastKind::Error),
        }
    }

    /// UE-237 confirmed delete; tabs on deleted files close.
    pub(in crate::app) fn explorer_delete_confirmed(&mut self, path: &Path) {
        match self.explorer.delete_entry(path) {
            Ok(()) => {
                let mut i = 0;
                while i < self.editors.len() {
                    let gone = self.editors[i]
                        .doc
                        .path
                        .as_deref()
                        .is_some_and(|p| p == path || p.starts_with(path));
                    if gone {
                        self.editors.remove(i);
                    } else {
                        i += 1;
                    }
                }
                if self.active >= self.editors.len() {
                    self.active = self.editors.len().saturating_sub(1);
                }
                self.toast(format!("Deleted {}", path.display()), ToastKind::Success);
            }
            Err(e) => self.toast(format!("Delete failed: {e:#}"), ToastKind::Error),
        }
    }

    pub(in crate::app) fn explorer_scroll_to(&mut self, y: u16) {
        let track = self.layout.sidebar_scrollbar;
        let total = self.explorer.entries.len();
        let page = track.height as usize;
        let max = total.saturating_sub(page);
        let row = y.saturating_sub(track.y) as usize;
        self.explorer.scroll = if track.height <= 1 {
            0
        } else {
            row.min(page - 1) * max / (page - 1)
        };
    }
}
