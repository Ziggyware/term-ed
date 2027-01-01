use super::*;

impl Worker {
    /// Ask the user (through the panel) to approve something.
    pub(super) fn permission(&mut self, tool_id: &str, title: &str) -> bool {
        if self.always_allow() || self.options.commands == CommandPolicy::Allow {
            return true;
        }
        self.next_id += 1;
        let rid = self.next_id;
        self.send(
            json!({"jsonrpc":"2.0","id":rid,"method":"session/request_permission","params":{
            "sessionId":"builtin","toolCall":{"toolCallId":tool_id,"title":title},
            "options":[{"optionId":"once","name":"Allow","kind":"allow_once"},
                       {"optionId":"always","name":"Always allow","kind":"allow_always"},
                       {"optionId":"no","name":"Reject","kind":"reject_once"}]}}),
        );
        let review_started = Instant::now();
        // A parked approval gets its own deadline — the remaining turn
        // budget — so it cannot hang the worker forever if nobody answers
        // (cancel/disconnect were the only exits before). Expiry rejects.
        let deadline = Instant::now() + self.remaining_budget();
        loop {
            if self.cancel.load(Ordering::SeqCst) {
                return false;
            }
            if Instant::now() >= deadline {
                self.notice(
                    &format!(
                        "Approval for {title} timed out with no answer; treating it as rejected."
                    ),
                    true,
                );
                return false;
            }
            match self.replies.recv_timeout(Duration::from_millis(200)) {
                Ok(v) if v.get("id").and_then(Value::as_u64) == Some(rid) => {
                    self.economics.human_review_minutes +=
                        review_started.elapsed().as_secs_f64() / 60.0;
                    let choice = v
                        .pointer("/result/outcome/optionId")
                        .and_then(Value::as_str)
                        .unwrap_or("no");
                    if choice == "always" {
                        self.always_allow_commands.store(true, Ordering::SeqCst);
                    }
                    return matches!(choice, "once" | "always");
                }
                Ok(v) => self.stash(v),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return false,
            }
        }
    }

    pub(super) fn run_code(&mut self, id: &str, a: &Value) -> Result<String, String> {
        let code = ["code", "script", "source", "command"]
            .into_iter()
            .find_map(|k| a.get(k).and_then(Value::as_str))
            .unwrap_or("")
            .trim();
        if code.is_empty() {
            return Err("run_code requires a non-empty `code` string".into());
        }
        let lang = ["language", "runtime", "interpreter", "lang"]
            .into_iter()
            .find_map(|k| a.get(k).and_then(Value::as_str))
            .unwrap_or("python")
            .trim()
            .to_ascii_lowercase();
        let extra_args: Vec<String> = a
            .get("args")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let work_dir = match a.get("cwd").and_then(Value::as_str).map(str::trim) {
            Some(d) if !d.is_empty() => {
                let p = Path::new(d);
                if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    self.cwd.join(p)
                }
            }
            _ => self.cwd.clone(),
        };
        let preview: String = code.lines().next().unwrap_or("").chars().take(72).collect();
        let title = format!("Run {lang} code `{preview}`");
        // The card must not claim the code is running before it is: evaluate
        // first, and when approval is needed show the card as awaiting
        // approval until the user answers. A parked approval otherwise looks
        // exactly like a hung run — nothing has spawned yet.
        let verdict = self
            .policy
            .evaluate_code(code, &lang, &work_dir.to_string_lossy());
        let prompt = |this: &mut Self, desc: &str| -> bool {
            if this.always_allow() || this.options.commands == CommandPolicy::Allow {
                return true;
            }
            this.tool_start(id, &format!("Awaiting approval: {title}"), "execute", None);
            this.permission(id, desc)
        };
        match verdict {
            PermissionVerdict::AutoAllow { .. } => {
                if self.options.commands == CommandPolicy::Ask
                    && !prompt(self, &format!("run {lang} code `{preview}`"))
                {
                    self.tool_end(id, false, vec![Self::text_block("Rejected by the user.")]);
                    return Ok("The user rejected this code execution.".into());
                }
            }
            PermissionVerdict::Block { score, reason } => {
                self.tool_start(id, &title, "execute", None);
                self.tool_end(
                    id,
                    false,
                    vec![Self::text_block(&format!(
                        "Blocked by policy (risk {:.2}): {reason}",
                        score
                    ))],
                );
                return Ok(format!("Code blocked by Jev risk policy: {reason}"));
            }
            PermissionVerdict::PromptUser { score, rationale } => {
                let prompt_desc = format!(
                    "run {lang} code `{preview}` (risk {:.2}: {})",
                    score, rationale
                );
                if !prompt(self, &prompt_desc) {
                    self.tool_end(id, false, vec![Self::text_block("Rejected by the user.")]);
                    return Ok("The user rejected this code execution.".into());
                }
            }
        }
        self.tool_start(id, &title, "execute", None);

        static CODE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let ext = match lang.as_str() {
            "python" | "python3" | "py" => "py",
            "powershell" | "pwsh" | "ps1" => "ps1",
            "node" | "javascript" | "js" => "js",
            "cmd" | "bat" | "batch" => "cmd",
            _ => "sh",
        };
        let script_path = std::env::temp_dir().join(format!(
            "termed-run-code-{}-{}.{}",
            std::process::id(),
            CODE_SEQ.fetch_add(1, Ordering::Relaxed),
            ext
        ));
        std::fs::write(&script_path, code)
            .map_err(|e| format!("cannot write temporary script: {e}"))?;

        let build_process = || -> Result<std::process::Command, String> {
            let script_str = script_path.to_string_lossy().into_owned();
            let mut cmd = match lang.as_str() {
                "python" | "python3" | "py" => {
                    // On Windows, `python3` usually resolves to the Microsoft
                    // Store AppExec alias in WindowsApps, which can detour
                    // through the Store instead of running the script; the
                    // `py` launcher and `python` are unambiguous there.
                    #[cfg(windows)]
                    let order = ["py", "python", "python3"];
                    #[cfg(not(windows))]
                    let order = ["python3", "python", "py"];
                    let bin = order
                        .into_iter()
                        .find_map(|cand| crate::plugin::path_candidates(cand).into_iter().next())
                        .ok_or_else(|| "Python interpreter not found on PATH".to_string())?;
                    let mut c = std::process::Command::new(&bin);
                    if bin
                        .file_stem()
                        .is_some_and(|s| s.eq_ignore_ascii_case("py"))
                    {
                        c.arg("-3");
                    }
                    c.arg(&script_path);
                    c.args(&extra_args);
                    c
                }
                "powershell" | "pwsh" | "ps1" => {
                    let bin = ["pwsh", "powershell"]
                        .into_iter()
                        .find_map(|cand| crate::plugin::path_candidates(cand).into_iter().next())
                        .ok_or_else(|| "PowerShell not found on PATH".to_string())?;
                    let mut c = std::process::Command::new(bin);
                    c.args([
                        "-NoProfile",
                        "-NonInteractive",
                        "-ExecutionPolicy",
                        "Bypass",
                        "-File",
                    ]);
                    c.arg(&script_path);
                    c.args(&extra_args);
                    c
                }
                "node" | "javascript" | "js" => {
                    let bin = crate::plugin::path_candidates("node")
                        .into_iter()
                        .next()
                        .ok_or_else(|| "Node.js not found on PATH".to_string())?;
                    let mut c = std::process::Command::new(bin);
                    c.arg(&script_path);
                    c.args(&extra_args);
                    c
                }
                "cmd" | "bat" | "batch" => {
                    let mut c = std::process::Command::new("cmd");
                    c.arg("/C").arg(&script_path).args(&extra_args);
                    c
                }
                _ => {
                    let mut cmd_line = format!("\"{script_str}\"");
                    for arg in &extra_args {
                        cmd_line.push(' ');
                        cmd_line.push_str(arg);
                    }
                    return build_shell_command_with(
                        &self.options.shell_command,
                        &cmd_line,
                        &work_dir,
                    );
                }
            };
            cmd.current_dir(&work_dir);
            crate::process_guard::configure(&mut cmd);
            Ok(cmd)
        };

        let mut process = match build_process() {
            Ok(p) => p,
            Err(e) => {
                let _ = std::fs::remove_file(&script_path);
                return Err(e);
            }
        };
        let started = Instant::now();
        process
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = match process.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = std::fs::remove_file(&script_path);
                return Err(format!("cannot run {lang}: {e}"));
            }
        };
        let take = |reader: Option<Box<dyn std::io::Read + Send>>| {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                // Keep head and tail: early diagnostics (the first
                // error line, a compiler's first failure) matter as
                // much as the final summary a tail-only buffer keeps.
                let mut head: Vec<u8> = Vec::new();
                let mut tail: Vec<u8> = Vec::new();
                let mut total = 0usize;
                if let Some(mut reader) = reader {
                    let mut chunk = [0u8; 4096];
                    loop {
                        match reader.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                total += n;
                                if head.len() < 2000 {
                                    let want = (2000 - head.len()).min(n);
                                    head.extend_from_slice(&chunk[..want]);
                                }
                                tail.extend_from_slice(&chunk[..n]);
                                if tail.len() > 8000 {
                                    tail.drain(..tail.len() - 8000);
                                }
                            }
                        }
                    }
                }
                let text = if total > 8000 {
                    let tail_start = tail.len().saturating_sub(6000);
                    format!(
                        "{}\n… [{} bytes omitted] …\n{}",
                        String::from_utf8_lossy(&head),
                        total.saturating_sub(8000),
                        String::from_utf8_lossy(&tail[tail_start..])
                    )
                } else {
                    String::from_utf8_lossy(&tail).into_owned()
                };
                let _ = tx.send(text);
            });
            rx
        };
        let out_rx = take(
            child
                .stdout
                .take()
                .map(|r| Box::new(r) as Box<dyn std::io::Read + Send>),
        );
        let err_rx = take(
            child
                .stderr
                .take()
                .map(|r| Box::new(r) as Box<dyn std::io::Read + Send>),
        );
        let status = loop {
            if let Ok(Some(status)) = child.try_wait() {
                break Some(status);
            }
            if self.cancel.load(Ordering::SeqCst)
                || started.elapsed() > Duration::from_secs(self.options.task_timeout_secs)
            {
                crate::process_guard::terminate(&mut child);
                break None;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        crate::process_guard::kill_group(&child);
        let _ = std::fs::remove_file(&script_path);
        let mut out = out_rx
            .recv_timeout(Duration::from_millis(500))
            .unwrap_or_else(|_| "[stdout pipe still held open by an escaped process]".into());
        out.push_str(
            &err_rx
                .recv_timeout(Duration::from_millis(500))
                .unwrap_or_else(|_| "[stderr pipe still held open by an escaped process]".into()),
        );
        let out = crate::ai::elide_middle(&out, 8000);
        let code_status = match status {
            Some(s) => format!("exit code {}", s.code().unwrap_or(-1)),
            None => "stopped (timeout or cancelled)".into(),
        };
        let shown: String = out
            .lines()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        self.tool_end(
            id,
            status.is_some_and(|s| s.success()),
            vec![Self::text_block(&format!("{code_status}\n{shown}"))],
        );
        Ok(format!("{code_status}\n{out}"))
    }

    pub(super) fn run_command(&mut self, id: &str, command: &str) -> Result<String, String> {
        let command = crate::shell::normalize_shell_command(command).into_boxed_str();
        let command = command.as_ref();
        let title = format!("Run `{command}`");

        // Pre-flight lexical analysis: redirect redundant file/navigation commands
        // to native tools and block workspace-escape traversal before prompting.
        match analyze_command(command, &self.cwd) {
            ShellAnalysis::Redirect(msg) => {
                self.tool_start(id, &title, "execute", None);
                self.tool_end(id, true, vec![Self::text_block(&msg)]);
                return Ok(format!("Redirected to native tool: {msg}"));
            }
            ShellAnalysis::Block(reason) => {
                self.tool_start(id, &title, "execute", None);
                self.tool_end(id, false, vec![Self::text_block(&reason)]);
                return Ok(format!("Error: {reason}"));
            }
            ShellAnalysis::Allow { .. } => {}
        }

        // Jev-governed permission risk evaluation
        let verdict = self
            .policy
            .evaluate_command(command, &self.cwd.to_string_lossy());
        self.agui.emit(
            "decision:evaluated",
            "builtin",
            json!({
                "metric": "shell_execution_risk",
                "command": command,
                "backend": self.decisions.backend_name(),
                "verdict": match &verdict {
                    PermissionVerdict::AutoAllow { score, rationale } => json!({"type": "AutoAllow", "score": score, "rationale": rationale}),
                    PermissionVerdict::PromptUser { score, rationale } => json!({"type": "PromptUser", "score": score, "rationale": rationale}),
                    PermissionVerdict::Block { score, reason } => json!({"type": "Block", "score": score, "reason": reason}),
                }
            }),
        );

        // Same honesty rule as run_code: while approval is outstanding the
        // card says so, instead of claiming the command is already running.
        let prompt = |this: &mut Self, desc: &str| -> bool {
            if this.always_allow() || this.options.commands == CommandPolicy::Allow {
                return true;
            }
            this.tool_start(id, &format!("Awaiting approval: {title}"), "execute", None);
            this.permission(id, desc)
        };
        match verdict {
            PermissionVerdict::AutoAllow { .. } => {
                if self.options.commands == CommandPolicy::Ask
                    && !prompt(self, &format!("run `{command}`"))
                {
                    self.tool_end(id, false, vec![Self::text_block("Rejected by the user.")]);
                    return Ok("The user rejected this command.".into());
                }
            }
            PermissionVerdict::Block { score, reason } => {
                self.tool_start(id, &title, "execute", None);
                self.tool_end(
                    id,
                    false,
                    vec![Self::text_block(&format!(
                        "Blocked by policy (risk {:.2}): {reason}",
                        score
                    ))],
                );
                return Ok(format!("Command blocked by Jev risk policy: {reason}"));
            }
            PermissionVerdict::PromptUser { score, rationale } => {
                let prompt_desc = format!("run `{command}` (risk {:.2}: {})", score, rationale);
                if !prompt(self, &prompt_desc) {
                    self.tool_end(id, false, vec![Self::text_block("Rejected by the user.")]);
                    return Ok("The user rejected this command.".into());
                }
            }
        }
        self.tool_start(id, &title, "execute", None);
        let started = Instant::now();
        let mut process =
            build_shell_command_with(&self.options.shell_command, command, &self.cwd)?;
        process
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // The child needs its own process group (Unix) so the timeout /
        // cancel path's kill_group actually reaches its descendants;
        // run_code's builder configures its command, this one did not, so
        // a timed-out shell's children escaped the group kill.
        crate::process_guard::configure(&mut process);
        let mut child = process.spawn().map_err(|e| format!("cannot run: {e}"))?;
        // Drain without unbounded allocation. Never join forever if an
        // intentionally daemonized process escaped with an output pipe open.
        let take = |reader: Option<Box<dyn std::io::Read + Send>>| {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                // Keep head and tail: early diagnostics (the first
                // error line, a compiler's first failure) matter as
                // much as the final summary a tail-only buffer keeps.
                let mut head: Vec<u8> = Vec::new();
                let mut tail: Vec<u8> = Vec::new();
                let mut total = 0usize;
                if let Some(mut reader) = reader {
                    let mut chunk = [0u8; 4096];
                    loop {
                        match reader.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                total += n;
                                if head.len() < 2000 {
                                    let want = (2000 - head.len()).min(n);
                                    head.extend_from_slice(&chunk[..want]);
                                }
                                tail.extend_from_slice(&chunk[..n]);
                                if tail.len() > 8000 {
                                    tail.drain(..tail.len() - 8000);
                                }
                            }
                        }
                    }
                }
                let text = if total > 8000 {
                    let tail_start = tail.len().saturating_sub(6000);
                    format!(
                        "{}\n… [{} bytes omitted] …\n{}",
                        String::from_utf8_lossy(&head),
                        total.saturating_sub(8000),
                        String::from_utf8_lossy(&tail[tail_start..])
                    )
                } else {
                    String::from_utf8_lossy(&tail).into_owned()
                };
                let _ = tx.send(text);
            });
            rx
        };
        let out_rx = take(
            child
                .stdout
                .take()
                .map(|r| Box::new(r) as Box<dyn std::io::Read + Send>),
        );
        let err_rx = take(
            child
                .stderr
                .take()
                .map(|r| Box::new(r) as Box<dyn std::io::Read + Send>),
        );
        let status = loop {
            if let Ok(Some(status)) = child.try_wait() {
                break Some(status);
            }
            if self.cancel.load(Ordering::SeqCst)
                || started.elapsed() > Duration::from_secs(self.options.task_timeout_secs)
            {
                crate::process_guard::terminate(&mut child);
                break None;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        // Even a successfully exited shell must not leave background jobs.
        crate::process_guard::kill_group(&child);
        let mut out = out_rx
            .recv_timeout(Duration::from_millis(500))
            .unwrap_or_else(|_| "[stdout pipe still held open by an escaped process]".into());
        out.push_str(
            &err_rx
                .recv_timeout(Duration::from_millis(500))
                .unwrap_or_else(|_| "[stderr pipe still held open by an escaped process]".into()),
        );
        let mut out = crate::ai::elide_middle(&out, 8000);
        // A WSL relay error means the shell was a launcher stub (bash.exe /
        // wsl.exe in the Windows system directory), not a real shell.
        if out.contains("CreateProcessCommon") {
            out.push_str(
                "\n[hint: this shell relayed to WSL instead of running the command \
                 (a launcher stub like C:\\Windows\\System32\\bash.exe). Use a real \
                 shell — Git for Windows' sh, or cmd.exe — or set TERMED_SHELL \
                 accordingly.]",
            );
        }
        let code = match status {
            Some(s) => format!("exit code {}", s.code().unwrap_or(-1)),
            None => "stopped (timeout or cancelled)".into(),
        };
        let shown: String = out
            .lines()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        self.tool_end(
            id,
            status.is_some_and(|s| s.success()),
            vec![Self::text_block(&format!("{code}\n{shown}"))],
        );
        Ok(format!("{code}\n{out}"))
    }

    /// Download and run the on-device ONNX AI. `status` probes the embedded
    /// server without starting anything; `download` fetches the model into
    /// the local cache (no ONNX Runtime needed); `start` starts the server
    /// and switches this session to on-device inference.
    pub(super) fn local_inference(&mut self, id: &str, action: &str, model: &str) -> Result<String, String> {
        let (title, tool_kind) = match action {
            "status" => ("Local ONNX status", "read"),
            "download" => ("Download ONNX model", "fetch"),
            "start" => ("Start ONNX server", "execute"),
            _ => ("Local ONNX", "other"),
        };
        self.tool_start(id, title, tool_kind, None);
        let endpoint = crate::provider::local_endpoint(&self.options);

        let requested = {
            let m = model.trim();
            if !m.is_empty() {
                m.to_string()
            } else if self.options.uses_local() {
                // The configured local model only makes sense for the local provider;
                // anything else is a remote model id and must not be read as an ONNX id.
                self.model.clone()
            } else {
                String::new()
            }
        };

        match action {
            "status" => {
                let out = match crate::local_server::probe(&self.http, &endpoint) {
                    Some(info) => {
                        let status = info.get("status").and_then(Value::as_str).unwrap_or("?");
                        let loaded = info.get("model").and_then(Value::as_str).unwrap_or("?");
                        let detail = match info.get("error").and_then(Value::as_str) {
                            Some(error) => format!(" ({error})"),
                            None => String::new(),
                        };
                        let runtime = info
                            .get("runtime")
                            .map(|r| format!(" runtime={r}"))
                            .unwrap_or_default();
                        let memory = crate::local_server::memory_hacks_summary(&info)
                            .map(|s| format!(" {s}"))
                            .unwrap_or_default();
                        format!(
                            "Local ONNX server at {endpoint}: status {status} (model {loaded}){detail}{runtime}{memory}"
                        )
                    }
                    None => format!(
                        "Local ONNX server is not started yet (nothing answers at \
                         {endpoint}). termed starts and manages it automatically on \
                         first chat or embedding use; action 'start' forces it now, \
                         and action 'download' only pre-fetches the model."
                    ),
                };
                self.tool_end(id, true, vec![Self::text_block(&out)]);
                Ok(out)
            }
            "download" => {
                self.notice(
                    "Downloading the ONNX model (first run may take a few minutes)…",
                    false,
                );
                match crate::local_server::prefetch(
                    &requested,
                    &self.options.embedding_model,
                    &self.options.onnx,
                    &self.options.python_command,
                ) {
                    Ok(()) => {
                        let name = crate::local_server::model_for(&requested);
                        let out = format!(
                            "Downloaded {name} to ~/.config/termed/onnx-models/. \
                             termed will start the local ONNX AI automatically on \
                             first use."
                        );
                        self.tool_end(id, true, vec![Self::text_block(&out)]);
                        Ok(out)
                    }
                    Err(e) => Err(e),
                }
            }
            "start" => {
                let wait_requested = requested;
                self.local_requested_model = wait_requested.clone();
                let cancel = self.cancel.clone();
                let waiting = |elapsed: Duration| {
                    self.heartbeat_notice(&format!(
                        "Waiting for the local ONNX server ({}s); the first run downloads the model.",
                        elapsed.as_secs()
                    ))
                };
                self.notice(
                    "Starting the local ONNX server (the first run downloads the model and can take a few minutes)…",
                    false,
                );
                match crate::local_server::ensure_running(
                    &self.http,
                    &endpoint,
                    &wait_requested,
                    &self.options.embedding_model,
                    &self.options.onnx,
                    &self.options.python_command,
                    move || cancel.load(Ordering::SeqCst),
                    waiting,
                ) {
                    Ok(ensured) => {
                        if let Some(notice) = &ensured.notice {
                            self.notice(notice, false);
                        }
                        let endpoint = ensured.endpoint;
                        let model = ensured.model;
                        self.notice(
                            &format!("Local ONNX server is running ({model}). Using on-device inference for this session."),
                            false,
                        );
                        // The user asked for on-device inference, so keep it
                        // across turns instead of reverting to the provider.
                        if self.local.is_none() {
                            self.saved_custom = Some((
                                std::mem::take(&mut self.model),
                                std::mem::take(&mut self.models),
                            ));
                        }
                        self.local_sticky = true;
                        self.models = crate::provider::local_models();
                        if !self.models.iter().any(|(id, _)| *id == model) {
                            self.models
                                .insert(0, (model.clone(), format!("Local ONNX · {model}")));
                        }
                        let out = format!(
                            "Local ONNX server is running ({model}). On-device inference is now active for this session."
                        );
                        self.model = model.clone();
                        self.local = Some(crate::config::LocalInference { endpoint, model });
                        self.notify_local_inference();
                        self.send(json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"builtin",
                            "update":{"sessionUpdate":"config_option_update","configOptions":self.config_options()}}}));
                        self.tool_end(id, true, vec![Self::text_block(&out)]);
                        Ok(out)
                    }
                    Err(e) => Err(e),
                }
            }
            other => Err(format!(
                "unknown local_inference action '{other}' (expected status, download or start)"
            )),
        }
    }
}
