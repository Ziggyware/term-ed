//! App methods: terminal (split from app.rs by cohesion).

use super::*;

impl App {
    /// Create a new terminal window and open it docked at the bottom.
    pub fn new_terminal(&mut self) {
        let id = self.next_terminal_id;
        self.next_terminal_id += 1;
        let mut terminal = Terminal::new(id, Rect::default());
        terminal.rect = Rect::new(0, 0, 200, 12); // clamped to screen by apply_docking
        terminal.docked = true;
        terminal.prompt();
        self.dock.add_terminal(&terminal);
        self.terminals.push(terminal);
        self.focus_terminal(id);
        self.toast("New terminal opened", ToastKind::Info);
    }

    /// Give keyboard focus to terminal `id` and raise its window.
    pub(in crate::app) fn focus_terminal(&mut self, id: u64) {
        if !self.terminals.iter().any(|t| t.id == id) {
            self.dock.focused = None;
            return;
        }
        for t in &mut self.terminals {
            t.focused = t.id == id;
        }
        self.dock.sync_focus_from_terminals(&self.terminals);
        self.dock.raise_focused();
        self.terminal_focused = true;
        self.focus = Focus::Terminal;
    }

    /// Close the currently focused terminal window.
    pub fn close_focused_terminal(&mut self) {
        let Some(id) = self.dock.focused else { return };
        self.terminals.retain(|t| t.id != id);
        self.dock
            .windows
            .retain(|w| w.kind != WindowKind::Terminal(id));
        // Topmost remaining window inherits focus.
        if let Some(top) = self.dock.windows.last().map(|w| w.id) {
            self.focus_terminal(top);
        } else {
            self.terminal_focused = false;
            self.dock.focused = None;
            if !self.editors.is_empty() {
                self.focus = Focus::Editor;
            }
        }
    }

    pub(in crate::app) fn notebook_run_cell(&mut self, index: usize) {
        let Some(mut nb) = self.current_notebook() else {
            self.toast("Open a .ipynb notebook first", ToastKind::Info);
            return;
        };
        let is_code = nb
            .cell(index)
            .is_some_and(|c| c.kind == crate::core::notebook::CellKind::Code);
        if !is_code {
            if let Some(cell) = nb.cell(index) {
                self.clipboard.set(cell.source.clone(), false);
                self.toast(
                    format!("Cell {} source copied", index + 1),
                    ToastKind::Success,
                );
            }
            return;
        }
        if let Err(e) = self.notebook_ensure_kernel(&nb) {
            self.toast(e, ToastKind::Error);
            return;
        }
        let timeout = crate::core::notebook::DEFAULT_KERNEL_TIMEOUT;
        let result = {
            let kernel = self.notebook_kernel.as_mut().expect("kernel ensured");
            crate::core::notebook::run_cell(&mut nb, index, kernel, timeout)
        };
        match result {
            Ok(()) => {
                self.notebook_write_back(&nb);
                self.toast(format!("Cell {} executed", index + 1), ToastKind::Success);
                self.notebook_cells();
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    pub(in crate::app) fn notebook_run_all(&mut self) {
        let Some(mut nb) = self.current_notebook() else {
            self.toast("Open a .ipynb notebook first", ToastKind::Info);
            return;
        };
        if let Err(e) = self.notebook_ensure_kernel(&nb) {
            self.toast(e, ToastKind::Error);
            return;
        }
        let timeout = crate::core::notebook::DEFAULT_KERNEL_TIMEOUT;
        let result = {
            let kernel = self.notebook_kernel.as_mut().expect("kernel ensured");
            crate::core::notebook::run_all_code_cells(&mut nb, kernel, timeout)
        };
        match result {
            Ok(n) => {
                self.notebook_write_back(&nb);
                self.toast(format!("Executed {n} code cell(s)"), ToastKind::Success);
                self.notebook_cells();
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    /// UE-340: watch mode — rerun a task when its files change.
    pub(in crate::app) fn task_watch_toggle(&mut self) {
        if self.task_watcher.take().is_some() {
            self.toast("Task watch mode off", ToastKind::Info);
            return;
        }
        if self.workspace_restricted() {
            self.toast(
                "Workspace is restricted — trust it before running tasks",
                ToastKind::Error,
            );
            return;
        }
        let tasks = self.all_tasks();
        let Some(task) = tasks
            .iter()
            .find(|t| t.is_watchable())
            .or_else(|| tasks.first())
            .cloned()
        else {
            self.toast("No tasks found to watch", ToastKind::Info);
            return;
        };
        let watcher = crate::core::tasks::FileWatcher::for_task(&self.explorer.root, &task);
        let label = task.label.clone();
        self.task_cache = tasks;
        self.task_watcher = Some((label.clone(), watcher));
        self.toast(
            format!("Watching for changes — task '{label}' reruns on save (toggle to stop)"),
            ToastKind::Success,
        );
        self.run_task_label(&label);
    }

    pub(in crate::app) fn poll_task_watcher(&mut self) -> bool {
        let Some((label, watcher)) = &mut self.task_watcher else {
            return false;
        };
        let changed = watcher.poll();
        if changed.is_empty() {
            return false;
        }
        let label = label.clone();
        self.toast(
            format!("{} file(s) changed — rerunning '{label}'", changed.len()),
            ToastKind::Info,
        );
        self.run_task_label(&label);
        true
    }

    // ---- UE round 18 helpers (UE-341..UE-360) ----

    pub(in crate::app) fn task_output_push(&mut self, line: String) {
        self.task_output_lines.push(line);
        if self.task_output_lines.len() > 1000 {
            let excess = self.task_output_lines.len() - 1000;
            self.task_output_lines.drain(..excess);
        }
    }

    pub(in crate::app) fn task_output_list(&mut self) {
        // Refresh from the terminal tail so the channel shows real
        // task output, not just launch lines (UE-347).
        if let Some(term) = self.terminals.last() {
            let tail: Vec<String> = term.lines.iter().rev().take(200).cloned().collect();
            if !tail.is_empty() {
                let mut lines: Vec<String> = tail.into_iter().rev().collect();
                lines.retain(|l| !l.trim().is_empty());
                if !lines.is_empty() {
                    self.task_output_lines = lines;
                }
            }
        }
        let mut rows = vec![(
            format!(
                "☰ {} line(s) in task output channel",
                self.task_output_lines.len()
            ),
            "Enter copies a line; desktop Output panel paints the same channel".into(),
            String::new(),
        )];
        for line in &self.task_output_lines {
            rows.push((line.clone(), String::new(), line.clone()));
        }
        if self.task_output_lines.is_empty() {
            rows.push((
                "No task output yet — run a task first".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::TaskOutput, rows);
    }

    pub(in crate::app) fn run_argv_in_terminal(&mut self, argv: &[String]) {
        if argv.is_empty() {
            return;
        }
        let quoted: Vec<String> = argv
            .iter()
            .map(|a| {
                if a.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+".contains(c))
                {
                    a.clone()
                } else {
                    format!("'{}'", a.replace('\'', "'\\''"))
                }
            })
            .collect();
        if self.terminals.is_empty() {
            self.new_terminal();
        }
        if let Some(t) = self.terminals.last_mut() {
            t.input = quoted.join(" ");
            t.input_cursor = t.input.len();
            t.submit_input();
        }
        self.focus = Focus::Terminal;
    }

    pub(in crate::app) fn test_run_all(&mut self) {
        // Framework from the workspace shape: Cargo.toml wins, then go.mod,
        // package.json, else pytest.
        let root = &self.explorer.root;
        let framework = if root.join("Cargo.toml").exists() {
            "cargo"
        } else if root.join("go.mod").exists() {
            "go"
        } else if root.join("package.json").exists() {
            "jest"
        } else {
            "pytest"
        };
        let argv = crate::core::test_explorer::run_all_argv(framework);
        self.run_argv_in_terminal(&argv);
    }

    /// UE-206: run an invented entry through the existing agent. The
    /// composed prompt goes into the agent input (appended, never
    /// clobbering what the user typed) and `agent_send` applies the
    /// normal save/permission flow; if a turn is already running the
    /// prompt stays in the input box instead of being lost.
    pub fn run_invented_ai(&mut self, entry: &crate::core::ai_menu::InventedEntry) {
        // UE-226: learn from picks; persisted with the session.
        self.ai_pick_history.record(&entry.title);
        self.save_session();
        if !self.agent.input.trim().is_empty() && !self.agent.input.ends_with('\n') {
            self.agent.input.push_str("\n\n");
        }
        self.agent.input.push_str(&entry.prompt);
        self.agent.cursor = self.agent.input.chars().count();
        self.show_agent = true;
        self.agent_expanded = false;
        self.focus = Focus::Agent;
        self.agent_send();
    }

    // ================================================================ plugins

    /// Start a plugin command (palette entry or keybinding).
    pub fn run_plugin(&mut self, pi: usize, ci: usize) {
        if self.editor().is_some_and(|e| e.doc.is_read_only()) {
            self.toast(
                "Binary previews are read-only; open a text member to run editor plugins",
                ToastKind::Error,
            );
            return;
        }
        let file = self.editor().and_then(|e| e.doc.path.clone());
        if let Err(e) = self.plugins.run_request(pi, ci, file.as_deref(), json!({})) {
            self.toast(e, ToastKind::Error);
            return;
        }
        let name = self
            .plugins
            .plugins
            .get(pi)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        if let Some(err) = self.plugins.start_errors.get(&pi).cloned() {
            self.toast(format!("Could not start {name}: {err}"), ToastKind::Error);
        } else if !self.plugins.running_plugin(pi) {
            self.toast(format!("{name} is not running"), ToastKind::Error);
        }
    }

    pub fn run_tool(&mut self, tool: Tool) {
        match tool {
            Tool::Cmd(c) => {
                self.run(c);
                self.mods.spend();
            }
            Tool::Key(k) => self.press(k),
            Tool::Mod(m) => self.mods.tap(m),
            Tool::BoxMode => {
                if self.mods.box_mode() {
                    self.mods.alt = Latch::Off;
                    self.mods.shift = Latch::Off;
                } else {
                    self.mods.alt = Latch::Locked;
                    self.mods.shift = Latch::Locked;
                    if !self.editors.is_empty() {
                        self.focus = Focus::Editor;
                    }
                }
            }
            Tool::Page => self.toolbar_page ^= 1,
        }
    }
}
