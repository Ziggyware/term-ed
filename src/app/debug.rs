//! App methods: debug (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn debug_panel_list(&mut self) {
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

    pub(in crate::app) fn debug_watch_list(&mut self) {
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

    pub(in crate::app) fn debug_console_list(&mut self) {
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

    pub(in crate::app) fn save_breakpoints(&mut self) {
        let path = crate::config::config_dir().join("breakpoints.txt");
        if let Err(e) = self.breakpoints.save(&path) {
            self.toast(e, ToastKind::Error);
        }
    }

    pub(in crate::app) fn breakpoint_toggle(&mut self) {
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

    pub(in crate::app) fn breakpoint_list(&mut self) {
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

    pub(in crate::app) fn breakpoint_condition_prompt(&mut self) {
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

    pub(in crate::app) fn launch_config_list(&mut self) {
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

    // ---- UE-281/282: live DAP session ----

    pub(in crate::app) fn launch_configs(&self) -> Result<Vec<crate::core::debug::LaunchConfig>, String> {
        let root = &self.explorer.root;
        for rel in [".termed/launch.json", ".vscode/launch.json"] {
            let path = root.join(rel);
            if path.exists() {
                let text = std::fs::read_to_string(&path)
                    .map_err(|e| format!("Cannot read {rel}: {e}"))?;
                return crate::core::debug::parse_launch(&text);
            }
        }
        Err("No launch.json — create .termed/launch.json (VS Code format)".into())
    }

    pub(in crate::app) fn debug_launch_live(&mut self) {
        if self.workspace_restricted() {
            self.toast(
                "Workspace is restricted — trust it before debug launch",
                ToastKind::Error,
            );
            return;
        }
        let configs = match self.launch_configs() {
            Ok(c) if !c.is_empty() => c,
            Ok(_) => {
                self.toast("launch.json has no configurations", ToastKind::Error);
                return;
            }
            Err(e) => {
                self.toast(e, ToastKind::Error);
                return;
            }
        };
        let rows = configs
            .iter()
            .enumerate()
            .map(|(i, c)| {
                (
                    format!("▶ {} (live DAP)", c.name),
                    format!("{} {}", c.program, c.args.join(" ")),
                    i.to_string(),
                )
            })
            .collect();
        self.launch_cache = configs;
        self.open_list(ListKind::LaunchLive, rows);
    }

    pub(in crate::app) fn debug_start_config(&mut self, index: usize) {
        let Some(config) = self.launch_cache.get(index).cloned() else {
            return;
        };
        // UE-281: JS/TS goes through the js-debug TCP adapter.
        if crate::core::dap_session::adapter_for_program(&config.program).is_none()
            && crate::core::dap_session::is_js_debug_program(&config.program)
        {
            let root = self.explorer.root.clone();
            match crate::core::dap_session::DapSession::launch_js_debug(
                &config,
                &self.breakpoints,
                &root,
            ) {
                Ok(session) => {
                    self.dap_session = Some(session);
                    self.dap_stopped = None;
                    self.toast(
                        format!("Debug session starting: {} via js-debug", config.name),
                        ToastKind::Success,
                    );
                    return;
                }
                Err(e) => self.toast(
                    format!("js-debug launch failed ({e}) — running in terminal instead"),
                    ToastKind::Info,
                ),
            }
            let mut argv = vec![config.program.clone()];
            argv.extend(config.args.iter().cloned());
            self.run_argv_in_terminal(&argv);
            return;
        }
        let Some(adapter) = crate::core::dap_session::adapter_for_program(&config.program) else {
            self.toast(
                format!(
                    "No known debug adapter for {} — running in terminal instead",
                    config.program
                ),
                ToastKind::Info,
            );
            let mut argv = vec![config.program.clone()];
            argv.extend(config.args.iter().cloned());
            self.run_argv_in_terminal(&argv);
            return;
        };
        let root = self.explorer.root.clone();
        match crate::core::dap_session::DapSession::launch(
            &adapter,
            &config,
            &self.breakpoints,
            &root,
        ) {
            Ok(session) => {
                self.dap_session = Some(session);
                self.dap_stopped = None;
                self.toast(
                    format!("Debug session starting: {} via {}", config.name, adapter[0]),
                    ToastKind::Success,
                );
            }
            Err(e) => self.toast(format!("Debug launch failed: {e}"), ToastKind::Error),
        }
    }

    /// Poll the live session from tick(); surface state changes and jump
    /// to the stopped line. Returns true when a redraw is worthwhile.
    pub fn dap_poll(&mut self) -> bool {
        let Some(session) = &mut self.dap_session else {
            return false;
        };
        let events = session.poll();
        if events.is_empty() {
            return false;
        }
        let state = session.state().clone();
        for ev in &events {
            if ev.kind == "stopped" {
                if let Some(s) = &mut self.dap_session {
                    let _ = s.request_stack();
                }
                // UE-338: auto-evaluate watch expressions on stop,
                // sequentially (DAP evaluate has one result slot).
                self.watch_eval_queue = self
                    .debug_console
                    .watches
                    .pending_evaluations()
                    .into_iter()
                    .collect();
                self.watch_eval_inflight = None;
            }
            if (ev.kind == "evaluate" || ev.kind == "error")
                && let Some(id) = self.watch_eval_inflight.take()
            {
                let value = self
                    .dap_session
                    .as_ref()
                    .and_then(|s| s.last_evaluation().map(str::to_string))
                    .unwrap_or_else(|| ev.summary.clone());
                if let Some(err) = value.strip_prefix("error: ") {
                    self.debug_console.watches.record_error(id, err.to_string());
                } else {
                    self.debug_console
                        .watches
                        .record_value(id, value, None, Some(now_ms()));
                }
            }
        }
        // UE-338: send the next queued watch evaluation, one at a time.
        if self.watch_eval_inflight.is_none()
            && let Some((id, expr)) = self.watch_eval_queue.pop_front()
        {
            match self.dap_session.as_mut().map(|s| s.evaluate(&expr)) {
                Some(Ok(())) => self.watch_eval_inflight = Some(id),
                Some(Err(e)) => {
                    self.debug_console.watches.record_error(id, e);
                }
                None => self.watch_eval_queue.clear(),
            }
        }
        match state {
            crate::core::dap_session::SessionState::Stopped { reason, .. } => {
                self.toast(format!("⏸ Debug stopped: {reason}"), ToastKind::Info);
                // Jump once stack frames arrive (next poll sees them).
                if let Some(frame) = self
                    .dap_session
                    .as_ref()
                    .and_then(|s| s.stack().first().cloned())
                    && let Some(path) = &frame.path
                {
                    let target = (path.clone(), frame.line);
                    if self.dap_stopped.as_ref() != Some(&target) {
                        self.dap_stopped = Some(target);
                        let full = if Path::new(path).is_absolute() {
                            PathBuf::from(path)
                        } else {
                            self.explorer.root.join(path)
                        };
                        self.open_file(&full);
                        if let Some(e) = self.editor_mut() {
                            e.goto_line(frame.line);
                            e.scroll_into_view();
                        }
                        self.focus = Focus::Editor;
                    }
                }
            }
            crate::core::dap_session::SessionState::Terminated => {
                self.toast("Debug session terminated", ToastKind::Info);
                self.dap_stopped = None;
            }
            crate::core::dap_session::SessionState::Failed(e) => {
                self.toast(format!("Debug session failed: {e}"), ToastKind::Error);
            }
            _ => {}
        }
        true
    }

    pub(in crate::app) fn debug_control(&mut self, action: &str) {
        let Some(session) = &mut self.dap_session else {
            self.toast(
                "No live debug session — Debug: Launch Live Session",
                ToastKind::Info,
            );
            return;
        };
        let result = match action {
            "continue" => session.continue_exec(),
            "next" => session.next(),
            "step-in" => session.step_in(),
            "step-out" => session.step_out(),
            "pause" => session.pause(),
            _ => Ok(()),
        };
        match result {
            Ok(()) => self.toast(format!("Debug: {action}"), ToastKind::Info),
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    pub(in crate::app) fn debug_call_stack(&mut self) {
        let Some(session) = &mut self.dap_session else {
            self.toast("No live debug session", ToastKind::Info);
            return;
        };
        let _ = session.request_stack();
        let frames = session.stack().to_vec();
        if frames.is_empty() {
            self.toast("Call stack requested — reopen in a moment", ToastKind::Info);
            return;
        }
        let rows = frames
            .iter()
            .map(|f| {
                (
                    format!(
                        "{}  {}:{}",
                        f.name,
                        f.path.as_deref().unwrap_or("?"),
                        f.line + 1
                    ),
                    "Enter jumps + loads variables".into(),
                    format!("{}\t{}\t{}", f.path.as_deref().unwrap_or(""), f.line, f.id),
                )
            })
            .collect();
        self.open_list(ListKind::DebugStack, rows);
    }

    pub(in crate::app) fn debug_variables(&mut self) {
        let Some(session) = &mut self.dap_session else {
            self.toast("No live debug session", ToastKind::Info);
            return;
        };
        if let Some(frame) = session.stack().first().cloned() {
            let _ = session.request_variables(frame.id);
        }
        let vars = session.variables().to_vec();
        if vars.is_empty() {
            self.toast("Variables requested — reopen in a moment", ToastKind::Info);
            return;
        }
        let rows = vars
            .iter()
            .map(|v| {
                (
                    format!("{} = {}", v.name, v.value),
                    v.ty.clone(),
                    format!("{}\t{}", v.name, v.variables_reference),
                )
            })
            .collect();
        self.open_list(ListKind::DebugVars, rows);
    }

    pub(crate) fn debug_evaluate_expr(&mut self, expr: &str) {
        let Some(session) = &mut self.dap_session else {
            self.toast("No live debug session", ToastKind::Info);
            return;
        };
        match session.evaluate(expr.trim()) {
            Ok(()) => self.toast(
                format!(
                    "Evaluating `{}` — result in Debug: Session Output",
                    expr.trim()
                ),
                ToastKind::Info,
            ),
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    pub(in crate::app) fn debug_output(&mut self) {
        let Some(session) = &self.dap_session else {
            self.toast("No live debug session", ToastKind::Info);
            return;
        };
        let mut rows = vec![(
            format!("🐞 Debug session — {:?}", session.state()),
            String::new(),
            String::new(),
        )];
        if let Some(v) = session.last_evaluation() {
            rows.push((format!("= {v}"), "last evaluation".into(), String::new()));
        }
        for line in session.output_log() {
            rows.push((line.clone(), String::new(), String::new()));
        }
        self.open_list(ListKind::Info, rows);
    }

    // ---- Round 41: semantic breakpoints -> real debugger breakpoints ----

    /// Install breakpoints at every line whose meaning matches
    /// `condition` (decipher embedding above the floor). They are
    /// ordinary entries in the breakpoint store — persisted, shown in
    /// the gutter/panel, and sent to the DAP adapter on launch —
    /// tagged with a `semantic:` log message so they can be cleared
    /// as a group without touching hand-set breakpoints.
    pub(in crate::app) fn semantic_breakpoints_install(&mut self, condition: &str) {
        let Some(rel) = self.rel_current_file() else {
            self.toast("Open a saved file first", ToastKind::Info);
            return;
        };
        let (text, _, _) = self.decipher_buffer();
        let sites =
            crate::core::ai_decipher_views_r41::semantic_breakpoint_sites(&text, condition, 0.3);
        if sites.is_empty() {
            self.toast(
                format!("No lines match meaning '{condition}' strongly enough"),
                ToastKind::Info,
            );
            return;
        }
        let mut installed = 0usize;
        for (line, sim) in &sites {
            if self.breakpoints.get(&rel, *line).is_none() {
                self.breakpoints.toggle(&rel, *line);
                installed += 1;
            }
            self.breakpoints.set_log_message(
                &rel,
                *line,
                Some(format!("semantic: {condition} (match {sim:.2})")),
            );
        }
        self.save_breakpoints();
        self.toast(
            format!(
                "Semantic breakpoints: {installed} new, {} total site(s) for '{condition}' in {rel}",
                sites.len()
            ),
            ToastKind::Success,
        );
    }

    /// Remove only semantic-tagged breakpoints; hand-set ones stay.
    pub(in crate::app) fn semantic_breakpoints_clear(&mut self) {
        let before = self.breakpoints.breakpoints.len();
        self.breakpoints.breakpoints.retain(|b| {
            !b.log_message
                .as_deref()
                .is_some_and(|m| m.starts_with("semantic:"))
        });
        let removed = before - self.breakpoints.breakpoints.len();
        self.save_breakpoints();
        self.toast(
            format!("Removed {removed} semantic breakpoint(s)"),
            ToastKind::Info,
        );
    }
}
