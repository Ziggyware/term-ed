//! App methods: debug (split from app.rs by cohesion).

use super::*;

impl App {
    fn debug_panel_list(&mut self) {
        let mut rows = vec![(
            format!(
                "⬤ session: {}",
                match &self.dap_session {
                    Some(session) => format!("{:?}", session.state()),
                    None => "no session".to_string(),
                }
            ),
            match &self.dap_stopped {
                Some((path, line)) => format!("stopped at {path}:{}", line + 1),
                None => "launch live from the palette".into(),
            },
            String::new(),
        )];
        for bp in &self.breakpoints.breakpoints {
            rows.push((
                format!("⬤ {}", bp.label()),
                "breakpoint".into(),
                String::new(),
            ));
        }
        for watch in self.debug_console.watches.watches() {
            rows.push((watch.display(), "watch".into(), String::new()));
        }
        if rows.len() == 1 {
            rows.push((
                "No breakpoints or watches yet".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::DebugPanel, rows);
    }

    fn debug_watch_list(&mut self) {
        let mut rows = vec![(
            format!("👁 {} watch expression(s)", self.debug_console.watches.len()),
            "Enter removes; add via prompt row below".to_string(),
            String::new(),
        )];
        for watch in self.debug_console.watches.watches() {
            rows.push((
                watch.display(),
                if watch.enabled { "enabled" } else { "disabled" }.to_string(),
                watch.id.to_string(),
            ));
        }
        rows.push((
            "+ Add watch expression...".to_string(),
            "validated: assignments rejected".to_string(),
            "add".to_string(),
        ));
        self.open_list(ListKind::Watch, rows);
    }

    pub(crate) fn debug_watch_add(&mut self, expr: &str) {
        match self.debug_console.watches.add(expr.trim()) {
            Ok(_) => {
                self.toast("Watch added", ToastKind::Success);
                self.debug_watch_list();
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn debug_console_list(&mut self) {
        let mut rows: Vec<(String, String, String)> = self
            .debug_console
            .transcript_lines()
            .into_iter()
            .map(|l| (l, String::new(), String::new()))
            .collect();
        rows.push((
            "> Evaluate / REPL input...".to_string(),
            "Enter opens the prompt".to_string(),
            "input".to_string(),
        ));
        self.open_list(ListKind::Info, rows);
    }

    pub(crate) fn debug_console_submit(&mut self, input: &str) {
        match self.debug_console.submit(input) {
            Ok(class) => {
                if let Some(session) = &mut self.dap_session {
                    let _ = session.evaluate(input.trim());
                    self.debug_console
                        .record_notice("sent to debug adapter (repl)");
                } else {
                    self.debug_console
                        .record_notice(&format!("no live session; classified as {:?}", class.kind));
                }
                self.debug_console_list();
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn save_breakpoints(&mut self) {
        let path = crate::config::config_dir().join("breakpoints.txt");
        if let Err(e) = self.breakpoints.save(&path) {
            self.toast(e, ToastKind::Error);
        }
    }

    fn breakpoint_toggle(&mut self) {
        let Some(rel) = self.rel_current_file() else {
            self.toast("Open a saved file first", ToastKind::Info);
            return;
        };
        let line = self.editor().map(|e| e.cursor().0).unwrap_or(0);
        let set = self.breakpoints.toggle(&rel, line);
        self.save_breakpoints();
        self.toast(
            format!(
                "Breakpoint {} at {rel}:{}",
                if set { "set" } else { "removed" },
                line + 1
            ),
            ToastKind::Info,
        );
    }

    fn breakpoint_list(&mut self) {
        if self.breakpoints.breakpoints.is_empty() {
            self.toast("No breakpoints — toggle one at the caret", ToastKind::Info);
            return;
        }
        let mut bps: Vec<&crate::core::debug::Breakpoint> =
            self.breakpoints.breakpoints.iter().collect();
        bps.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
        let rows: Vec<(String, String, String)> = bps
            .iter()
            .map(|b| {
                (
                    format!("🔴 {}", b.label()),
                    "Enter jumps".into(),
                    format!("{}\t{}", b.path, b.line),
                )
            })
            .collect();
        self.open_list(ListKind::Breakpoints, rows);
    }

    fn breakpoint_condition_prompt(&mut self) {
        let Some(rel) = self.rel_current_file() else {
            self.toast("Open a saved file first", ToastKind::Info);
            return;
        };
        let line = self.editor().map(|e| e.cursor().0).unwrap_or(0);
        let current = self
            .breakpoints
            .get(&rel, line)
            .and_then(|b| {
                b.condition
                    .clone()
                    .or_else(|| b.log_message.as_ref().map(|m| format!("log: {m}")))
            })
            .unwrap_or_default();
        self.prompt_edit(
            "Breakpoint Condition",
            "Expression, or `log: message` for a logpoint; empty clears",
            &current,
            crate::management::EditTarget::BreakpointCondition { path: rel, line },
        );
    }

    pub(crate) fn breakpoint_condition_set(&mut self, path: &str, line: usize, input: &str) {
        let input = input.trim();
        if let Some(msg) = input.strip_prefix("log:") {
            self.breakpoints.set_condition(path, line, None);
            self.breakpoints
                .set_log_message(path, line, Some(msg.trim().to_string()));
        } else if input.is_empty() {
            self.breakpoints.set_condition(path, line, None);
            self.breakpoints.set_log_message(path, line, None);
        } else {
            self.breakpoints.set_log_message(path, line, None);
            self.breakpoints
                .set_condition(path, line, Some(input.to_string()));
        }
        self.save_breakpoints();
        self.toast(
            format!("Breakpoint at {path}:{} updated", line + 1),
            ToastKind::Success,
        );
    }

    fn launch_config_list(&mut self) {
        let root = self.explorer.root.clone();
        let candidates = [
            root.join(".termed/launch.json"),
            root.join(".vscode/launch.json"),
        ];
        let Some(path) = candidates.iter().find(|p| p.exists()) else {
            self.toast(
                "No launch.json — create .termed/launch.json (VS Code format)",
                ToastKind::Info,
            );
            return;
        };
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                self.toast(format!("Cannot read launch.json: {e}"), ToastKind::Error);
                return;
            }
        };
        match crate::core::debug::parse_launch(&text) {
            Ok(configs) => {
                let rows = configs
                    .iter()
                    .map(|c| {
                        (
                            format!("▶ {}", c.name),
                            format!(
                                "{} {} — Enter runs it + copies DAP payload",
                                c.program,
                                c.args.join(" ")
                            ),
                            serde_json::json!({
                                "name": c.name, "program": c.program, "args": c.args,
                            })
                            .to_string(),
                        )
                    })
                    .collect();
                self.open_list(ListKind::Launch, rows);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }
}
