use super::*;

impl Worker {
    /// Resolve a model-supplied path inside the project (never outside it).
    pub(super) fn resolve(&self, p: &str) -> Result<PathBuf, String> {
        crate::config::workspace_path(&self.cwd, p.trim())
    }

    /// Resolve a path for read-only inspection (`list_files`, `read_file`,
    /// `search`). Allows workspace paths plus non-private absolute paths that
    /// the user explicitly referenced in the conversation.
    pub(super) fn resolve_read(&self, p: &str) -> Result<PathBuf, String> {
        let trimmed = p.trim();
        if let Ok(path) = self.resolve(trimmed) {
            return Ok(path);
        }
        let candidate = Path::new(trimmed);
        if candidate.is_absolute()
            && !trimmed.contains("..")
            && !crate::credentials::is_private_path(candidate)
        {
            let norm = |s: &str| s.to_ascii_lowercase().replace('\\', "/");
            let target_norm = norm(trimmed);
            let mentioned = self.history.iter().any(|msg| {
                if msg.get("role").and_then(Value::as_str) != Some("user") {
                    return false;
                }
                let content = norm(msg.get("content").and_then(Value::as_str).unwrap_or(""));
                if content.contains(&target_norm) {
                    return true;
                }
                let mut anc = candidate.parent();
                while let Some(dir) = anc {
                    let d = norm(&dir.to_string_lossy());
                    let trimmed_d = d.trim_end_matches('/');
                    // Require at least two path segments (e.g. C:/dev/project)
                    if trimmed_d.matches('/').count() >= 2 && content.contains(trimmed_d) {
                        return true;
                    }
                    anc = dir.parent();
                }
                false
            });
            if mentioned {
                return Ok(crate::search::absolute_path(candidate));
            }
        }
        self.resolve(trimmed)
    }

    /// Project-relative path for tool output. Always `/`-separated: these
    /// strings reach the model (and the diff notice) as JSON, where a
    /// backslash reads as an escape and Windows would otherwise disagree
    /// with the search tools, which normalise the same way.
    pub(super) fn rel(&self, p: &Path) -> String {
        p.strip_prefix(&self.cwd)
            .unwrap_or(p)
            .display()
            .to_string()
            .replace('\\', "/")
    }

    pub(super) fn tool_start(&self, id: &str, title: &str, kind: &str, path: Option<&Path>) {
        let locs: Vec<Value> = path
            .map(|p| json!({"path":p.display().to_string()}))
            .into_iter()
            .collect();
        self.update(json!({"sessionUpdate":"tool_call","toolCallId":id,"title":title,"kind":kind,"status":"in_progress","locations":locs}));
        self.agui.emit(
            "tool:started",
            "builtin",
            json!({
                "tool_id": id,
                "title": title,
                "kind": kind,
                "path": path.map(|p| p.display().to_string()),
            }),
        );
    }

    pub(super) fn tool_end(&self, id: &str, ok: bool, content: Vec<Value>) {
        self.update(json!({"sessionUpdate":"tool_call_update","toolCallId":id,
            "status": if ok {"completed"} else {"failed"},"content":content}));
        self.agui.emit(
            "tool:completed",
            "builtin",
            json!({
                "tool_id": id,
                "status": if ok { "completed" } else { "failed" },
            }),
        );
    }

    pub(super) fn text_block(s: &str) -> Value {
        json!({"type":"content","content":{"type":"text","text":s}})
    }

    /// Finish a structured AI helper.  Errors are returned to `tool_outcome`,
    /// which owns the single failure terminal event.
    pub(super) fn ai_json_tool(&self, id: &str, result: Result<Value, String>) -> Result<String, String> {
        match result {
            Ok(output) => {
                self.tool_end(id, true, vec![Self::text_block(&output.to_string())]);
                Ok(output.to_string())
            }
            Err(error) => Err(error),
        }
    }

    /// Authorize and replay-guard a tool call before executing the legacy
    /// dispatch path.  Only successful mutating calls are cached; transient
    /// errors remain retryable and every attempt still passes policy checks.
    pub(super) fn run_tool(&mut self, id: &str, name: &str, a: &Value) -> String {
        let path = a
            .get("path")
            .or_else(|| a.get("file"))
            .and_then(Value::as_str)
            .map(PathBuf::from);
        // Native read tools intentionally support explicitly referenced
        // absolute paths.  The additional root restriction applies to writes
        // and whenever a caller configured capability roots.
        let path = if crate::ai::CapabilityPolicy::is_mutating(name)
            || !self.runtime.capabilities.allowed_roots.is_empty()
        {
            path
        } else {
            None
        };
        if let Err(error) = self.runtime.authorize(name, path.as_deref(), &self.cwd) {
            self.tool_start(id, name, "other", None);
            self.tool_end(id, false, vec![Self::text_block(&error)]);
            self.runtime.record_tool(name, false);
            return format!("Error: {error}");
        }
        let replayable = matches!(
            name,
            "edit_file"
                | "write_file"
                | "append_file"
                | "run_command"
                | "run_code"
                | "run_plugin"
                | "delegate_task"
                | "call_function"
        ) || (name == "ai_patch"
            && !a.get("dry_run").and_then(Value::as_bool).unwrap_or(true))
            || (matches!(
                name,
                "ai_fix_diagnostic" | "ai_test_gen" | "ai_conflict_resolve"
            ) && a.get("apply").and_then(Value::as_bool).unwrap_or(false));
        if replayable && let Some(cached) = self.runtime.idempotency.replay(name, a) {
            let ok = !cached.starts_with("Error:") && !cached.starts_with("Denied:");
            self.tool_start(id, name, "other", None);
            self.tool_end(id, ok, vec![Self::text_block(&cached)]);
            self.runtime.record_tool(name, ok);
            return cached;
        }
        // Long tools (release builds, test suites, downloads) emit a start
        // card and then silence for minutes. Heartbeat the elapsed time so
        // the user sees it is still running. The beat is flagged heartbeat:
        // display only, not progress — the running tool card itself is
        // what exempts legitimate work from Overwatch's idle-stall check,
        // and the absolute task deadline still bounds it. First beat at
        // 15s: fast tools stay quiet.
        let heartbeat_done = Arc::new(AtomicBool::new(false));
        {
            let done = heartbeat_done.clone();
            let cancel = self.cancel.clone();
            let out = self.out.clone();
            let tool_name = name.to_string();
            std::thread::spawn(move || {
                let started = Instant::now();
                let mut next = Duration::from_secs(15);
                while !done.load(Ordering::SeqCst) && !cancel.load(Ordering::SeqCst) {
                    if started.elapsed() >= next {
                        let text = format!(
                            "Running {tool_name}… {}s elapsed",
                            started.elapsed().as_secs()
                        );
                        out(
                            json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"builtin",
                            "update":{"sessionUpdate":"status","text":text,"heartbeat":true}}}),
                        );
                        next += Duration::from_secs(15);
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
            });
        }
        let result = self.run_tool_uncached(id, name, a);
        heartbeat_done.store(true, Ordering::SeqCst);
        let ok = !result.starts_with("Error:") && !result.starts_with("Denied:");
        if replayable && ok {
            self.runtime.idempotency.remember(name, a, result.clone());
        }
        self.runtime.record_tool(name, ok);
        self.observe_tool(name, a, &result, ok);
        result
    }

    fn file_revision(&self, rel: &str) -> Option<String> {
        let path = self.resolve(rel).ok()?;
        let meta = std::fs::metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > 2 * 1024 * 1024 {
            return None;
        }
        let (_, text) = read_text(&path).ok()?;
        Some(revision_of(&text))
    }

    /// Research observer for every tool call: trajectory shape,
    /// PatchProof evidence, RepoContext claims, and interventions
    /// that are actually acted on (compaction, relocalize/verifier
    /// hints, human escalation, oscillation stop) and surfaced.
    fn observe_tool(&mut self, name: &str, a: &Value, result: &str, ok: bool) {
        if self.turn_research.is_none() {
            return;
        }
        let arg = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let path = arg("path");
        let is_edit = ok
            && (matches!(name, "edit_file" | "write_file" | "append_file")
                || (name == "ai_patch"
                    && !a.get("dry_run").and_then(Value::as_bool).unwrap_or(true))
                || (matches!(name, "ai_fix_diagnostic" | "ai_conflict_resolve")
                    && a.get("apply").and_then(Value::as_bool).unwrap_or(false))
                || (name == "ai_test_gen"
                    && a.get("apply").and_then(Value::as_bool).unwrap_or(false)));
        // --- claims (RepoContext) ---
        if ok && name == "read_file" && !path.is_empty() {
            let revision = self.file_revision(&path);
            self.repo_context.add(
                ClaimKind::Fact,
                format!("read {path} ({} lines shown)", result.lines().count()),
                revision.map(|rev| (path.clone(), rev)),
            );
        }
        if ok && name == "search" {
            let first = result.lines().next().unwrap_or("no matches");
            self.repo_context.add(
                ClaimKind::Evidence,
                format!(
                    "search `{}`: {}",
                    arg("pattern"),
                    first.chars().take(140).collect::<String>()
                ),
                None,
            );
        }
        if is_edit {
            let mut edited: Vec<String> = Vec::new();
            if name == "ai_patch" {
                if let Some(patches) = a.get("patches").and_then(Value::as_array) {
                    for patch in patches {
                        if let Some(p) = patch.get("path").and_then(Value::as_str) {
                            edited.push(p.to_string());
                        }
                    }
                }
            } else if name == "ai_test_gen" {
                edited.push(arg("test_path"));
            } else {
                edited.push(path.clone());
            }
            for file in edited.into_iter().filter(|f| !f.is_empty()) {
                // Dual-control: claims resting on the pre-edit revision
                // are stale the moment we change the file ourselves.
                self.repo_context.invalidate_path(&file);
                let revision = self.file_revision(&file);
                self.repo_context.add(
                    ClaimKind::Fact,
                    format!("edited {file} this session"),
                    revision.map(|rev| (file.clone(), rev)),
                );
                if let Some(turn) = &mut self.turn_research {
                    turn.proof.add_file(&file);
                }
            }
        }
        // --- proof evidence + trajectory ---
        let mut milestone = is_edit;
        if let Some(turn) = &mut self.turn_research {
            let key = format!(
                "{name}:{}",
                [path.as_str(), &arg("pattern"), &arg("command")]
                    .into_iter()
                    .find(|v| !v.is_empty())
                    .unwrap_or("")
                    .chars()
                    .take(80)
                    .collect::<String>()
            );
            turn.monitor.observe(&key);
            if is_edit {
                let material = format!(
                    "{name}:{path}:{}",
                    [arg("new_text"), arg("content")]
                        .into_iter()
                        .find(|v| !v.is_empty())
                        .unwrap_or_else(|| result.chars().take(400).collect())
                );
                turn.monitor.record_patch(content_hash(&material));
            }
            if ok && matches!(name, "run_command" | "run_code") {
                let command = if name == "run_command" {
                    arg("command")
                } else {
                    arg("code").chars().take(80).collect()
                };
                let lower = command.to_ascii_lowercase();
                let passed = result.starts_with("exit code 0");
                let kind = if lower.contains("test") {
                    Some(VerificationKind::RegressionTests)
                } else if ["build", "check", "clippy", "lint", "tsc", "vet", "compile"]
                    .iter()
                    .any(|k| lower.contains(k))
                {
                    Some(VerificationKind::StaticAnalysis)
                } else {
                    None
                };
                if let Some(kind) = kind {
                    turn.proof.add_result(
                        kind,
                        passed,
                        format!(
                            "`{}` -> {}",
                            command.chars().take(100).collect::<String>(),
                            result.lines().next().unwrap_or("")
                        ),
                    );
                    milestone = milestone || passed;
                }
            }
            if ok && name == "ai_review" {
                let findings = serde_json::from_str::<Value>(result)
                    .ok()
                    .and_then(|v| v.get("findings").and_then(Value::as_array).map(|f| f.len()))
                    .unwrap_or(0);
                turn.proof.add_result(
                    VerificationKind::StaticAnalysis,
                    findings == 0,
                    format!("offline adversarial review: {findings} finding(s)"),
                );
            }
            if ok && name == "delegate_task" {
                let agent = arg("agent").to_ascii_lowercase();
                if agent.contains("review") || agent.contains("test") {
                    turn.proof.add_result(
                        VerificationKind::IndependentReview,
                        true,
                        format!("delegated {} completed", arg("agent")),
                    );
                    milestone = true;
                }
            }
            if milestone {
                turn.monitor.milestone();
                turn.fired.clear();
            }
        }
        // --- intervention ---
        // Configured trajectory thresholds + AI budget caps (tokens
        // real, cost unreported=0, wall from turn deadline) decide.
        let policy = SpinePolicy::new(&self.options.ai);
        let (tokens, wall_secs) = self
            .turn_research
            .as_ref()
            .map(|t| {
                let total = self.options.task_timeout_secs.max(1);
                let elapsed = total.saturating_sub(self.remaining_budget().as_secs());
                (t.tokens, elapsed)
            })
            .unwrap_or((0, 0));
        let action = if policy.budget_exceeded(tokens, 0, wall_secs).is_some() {
            TrajectoryAction::Stop
        } else {
            self.turn_research
                .as_ref()
                .map(|t| policy.trajectory_action(&t.monitor, tokens, 0, wall_secs))
                .unwrap_or(TrajectoryAction::Continue)
        };
        if action == TrajectoryAction::Continue {
            return;
        }
        let label = match action {
            TrajectoryAction::CompressContext => "compress",
            TrajectoryAction::Relocalize => "relocalize",
            TrajectoryAction::AddVerifier => "verifier",
            TrajectoryAction::AskHuman => "ask-human",
            TrajectoryAction::Stop => "stop",
            TrajectoryAction::Continue => unreachable!(),
        };
        let already = self
            .turn_research
            .as_ref()
            .is_some_and(|t| t.fired.contains(label));
        if already {
            return;
        }
        let intervention = TrajectoryMonitor::intervention(action);
        self.notice(
            &format!("Trajectory monitor: {intervention}"),
            action == TrajectoryAction::Stop,
        );
        self.agui.emit(
            "research:trajectory",
            "builtin",
            json!({"action": label, "intervention": intervention}),
        );
        match action {
            TrajectoryAction::CompressContext => {
                let system_len = self.system_prompt().len();
                compact_history(&mut self.history, system_len, &self.options);
                let claims = self
                    .repo_context
                    .render_compact(self.options.ai.context.budget_chars / 8);
                if let Some(turn) = &mut self.turn_research {
                    turn.pending_hints.push(format!(
                        "[termed] {intervention}. Re-ground on these compiled claims instead of re-reading:\n{claims}"
                    ));
                }
            }
            TrajectoryAction::Relocalize => {
                if let Some(turn) = &mut self.turn_research {
                    turn.pending_hints.push(format!(
                        "[termed] {intervention}. Use ai_nl_search or a targeted search to re-localize the exact file/symbol before any further edit, and state the localized cause."
                    ));
                }
            }
            TrajectoryAction::AddVerifier => {
                if let Some(turn) = &mut self.turn_research {
                    turn.verifier_required = true;
                    turn.escalated = true;
                    turn.pending_hints.push(format!(
                        "[termed] {intervention}. Delegate an independent reviewer (delegate_task) or run the test suite before finishing; self-review does not count as verification."
                    ));
                }
            }
            TrajectoryAction::AskHuman => {
                if let Some(turn) = &mut self.turn_research {
                    turn.escalated = true;
                    turn.pending_hints.push(format!(
                        "[termed] {intervention}. Stop exploring: summarize what is proven, what is blocked, and ask the user the single deciding question."
                    ));
                }
            }
            TrajectoryAction::Stop => {
                if let Some(turn) = &mut self.turn_research {
                    turn.escalated = true;
                    turn.stop_reason = Some(intervention.to_string());
                }
            }
            TrajectoryAction::Continue => {}
        }
        if let Some(turn) = &mut self.turn_research {
            turn.fired.insert(label);
        }
    }

    /// Dual-control check at each step boundary: if a file the
    /// compiled context rests on changed outside this agent's edits,
    /// invalidate those claims and tell the model before it acts on
    /// a stale picture.
    pub(super) fn check_external_changes(&mut self) {
        // Collect claimed (path, revision) pairs first; RepoContext
        // exposes live claims per kind.
        let mut claimed: Vec<(String, String)> = Vec::new();
        for kind in [ClaimKind::Fact, ClaimKind::Evidence, ClaimKind::Decision] {
            for claim in self.repo_context.live(kind) {
                if let Some((path, rev)) = &claim.source
                    && !claimed.iter().any(|(p, _)| p == path)
                {
                    claimed.push((path.clone(), rev.clone()));
                }
            }
        }
        let mut changed: Vec<String> = Vec::new();
        for (path, rev) in claimed.into_iter().take(32) {
            let ours = self
                .turn_research
                .as_ref()
                .is_some_and(|t| t.proof.files_changed.contains(&path));
            if ours {
                continue;
            }
            if let Some(current) = self.file_revision(&path)
                && current != rev
            {
                changed.push(path);
            }
        }
        for path in changed {
            let marked = self.repo_context.invalidate_path(&path);
            if marked > 0 {
                self.notice(
                    &format!(
                        "{path} changed outside the agent; {marked} context claim(s) invalidated."
                    ),
                    false,
                );
                if let Some(turn) = &mut self.turn_research {
                    turn.pending_hints.push(format!(
                        "[termed] Dual-control: {path} changed on disk outside your edits. Claims based on its old revision are stale; re-read it before relying on earlier conclusions."
                    ));
                }
            }
        }
    }

    fn run_tool_uncached(&mut self, id: &str, name: &str, a: &Value) -> String {
        let s = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        if self.options.read_only
            && matches!(
                name,
                "edit_file"
                    | "write_file"
                    | "append_file"
                    | "run_command"
                    | "run_code"
                    | "run_plugin"
                    | "local_inference"
                    | "ai_patch"
            )
        {
            self.tool_start(id, name, "other", None);
            self.tool_end(
                id,
                false,
                vec![Self::text_block("Denied: this agent is read-only")],
            );
            return "Error: this agent is read-only; do not attempt file edits, commands, plugins, or on-device inference.".into();
        }
        if matches!(name, "run_command" | "run_code")
            && self.options.commands == CommandPolicy::Deny
        {
            self.tool_start(id, name, "execute", None);
            self.tool_end(
                id,
                false,
                vec![Self::text_block("Commands are disabled in agent settings")],
            );
            return "Error: commands are disabled by agent settings; inspect files directly instead.".into();
        }
        let r = match name {
            "list_files" => self.list_files(id, &s("path"), &s("extension")),
            "read_file" => self.read_file(id, &s("path"), a),
            "read_files" => self.read_files(id, a),
            "search" => self.search(
                id,
                &s("pattern"),
                &s("path"),
                a.get("count_only")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            ),
            "edit_file" => self.edit_file(id, &s("path"), &s("old_text"), &s("new_text")),
            "write_file" => self.write_file(id, &s("path"), &s("content")),
            "append_file" => self.append_file(id, &s("path"), &s("content")),
            "run_command" => self.run_command(id, &s("command")),
            "run_code" => self.run_code(id, a),
            "local_inference" => self.local_inference(id, &s("action"), &s("model")),
            "ai_patch" => self.ai_patch(id, a),
            "ai_plan" => self.ai_plan(id, a),
            "ai_review" => self.ai_review(id, a),
            "ai_redact" => self.ai_redact(id, a),
            "ai_route" => self.ai_route(id, a),
            "ai_consensus" => self.ai_consensus(id, a),
            "ai_compact" => self.ai_compact(id, a),
            "ai_evaluate" => self.ai_evaluate(id, a),
            "ai_cognition" => self.ai_cognition(id, a),
            "ai_fix_diagnostic" => self.ai_fix_diagnostic(id, a),
            "ai_root_cause" => self.ai_root_cause(id, a),
            "ai_nl_search" => self.ai_nl_search(id, a),
            "ai_test_gen" => self.ai_test_gen(id, a),
            "ai_conflict_resolve" => self.ai_conflict_resolve(id, a),
            "ai_migrate" => self.ai_migrate(id, a),
            mcp_tool
                if self
                    .mcp
                    .as_ref()
                    .is_some_and(|hub| hub.is_mcp_tool(mcp_tool)) =>
            {
                self.mcp_tool(id, mcp_tool, a)
            }
            host if self
                .cached_tools_schema()
                .iter()
                .any(|t| t.pointer("/function/name").and_then(Value::as_str) == Some(host))
                || (self.options.generated_tools && host.starts_with("fn_")) =>
            {
                self.host_tool(id, host, a)
            }
            other => {
                self.tool_start(id, other, "other", None);
                Err(format!("unknown tool {other}"))
            }
        };
        self.tool_outcome(id, r)
    }

    pub(super) fn tool_outcome(&self, id: &str, r: Result<String, String>) -> String {
        match r {
            Ok(out) => out,
            Err(e) => {
                self.tool_end(id, false, vec![Self::text_block(&e)]);
                format!("Error: {e}")
            }
        }
    }

    /// Call a connected MCP server's tool. External code, external
    /// effects: permission-gated like a command, every call.
    fn mcp_tool(&mut self, id: &str, name: &str, arguments: &Value) -> Result<String, String> {
        self.tool_start(id, &format!("MCP {name}"), "other", None);
        if self.options.read_only {
            return Err("Denied: this agent is read-only; MCP tools may have side effects.".into());
        }
        if !self.permission(id, &format!("Call MCP tool {name}")) {
            return Err(format!("Denied: MCP tool {name} was not approved."));
        }
        let Some(hub) = &mut self.mcp else {
            return Err("MCP hub not connected".into());
        };
        hub.call(name, arguments.clone(), &mut self.mcp_host)
    }

    fn host_tool(&mut self, id: &str, name: &str, arguments: &Value) -> Result<String, String> {
        let rid = self.host_send(id, name, arguments);
        let pending = HashMap::from([(rid, ((), id.to_string(), name.to_string()))]);
        self.host_await(pending)
            .pop()
            .map_or_else(|| Err("Editor tool reply missing".into()), |(_, _, r)| r)
    }

    /// Issue a host tool request without waiting for its reply.
    pub(super) fn host_send(&mut self, id: &str, name: &str, arguments: &Value) -> u64 {
        self.tool_start(
            id,
            &format!(
                "{}{}",
                name.replace('_', " "),
                arguments
                    .get("agent")
                    .and_then(Value::as_str)
                    .map(|s| format!(" · {s}"))
                    .unwrap_or_default()
            ),
            "other",
            None,
        );
        self.next_id += 1;
        let rid = self.next_id;
        self.send(
            json!({"jsonrpc":"2.0","id":rid,"method":"termed/tools/call",
            "params":{"name":name,"arguments":arguments}}),
        );
        rid
    }

    /// Await every request in `pending` (rid → (tag, tool id, name)), in
    /// arrival order. Replies for other requests are stashed, never dropped.
    pub(super) fn host_await<T>(
        &mut self,
        mut pending: HashMap<u64, (T, String, String)>,
    ) -> Vec<(T, String, Result<String, String>)> {
        let mut done = Vec::with_capacity(pending.len());
        // Cap at the remaining turn budget (was task_timeout + 30s from
        // whenever the wait happened to start, overshooting the deadline).
        let limit = self.remaining_budget();
        let started = Instant::now();
        while !pending.is_empty() {
            let ready: Vec<u64> = pending
                .keys()
                .copied()
                .filter(|rid| self.stashed.contains_key(rid))
                .collect();
            for rid in ready {
                let reply = self.stashed.remove(&rid).unwrap_or_default();
                let (tag, id, name) = pending.remove(&rid).expect("pending rid");
                let outcome = self.host_reply(&id, &name, &reply);
                done.push((tag, id, outcome));
            }
            if pending.is_empty() {
                break;
            }
            let failure = if self.cancel.load(Ordering::SeqCst) {
                Some("Cancelled")
            } else if started.elapsed() > limit {
                Some("Editor tool timed out")
            } else {
                match self.replies.recv_timeout(Duration::from_millis(100)) {
                    Ok(v) => {
                        self.stash(v);
                        None
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                    Err(_) => Some("Editor disconnected"),
                }
            };
            if let Some(e) = failure {
                done.extend(
                    pending
                        .drain()
                        .map(|(_, (tag, id, _))| (tag, id, Err(e.into()))),
                );
            }
        }
        done
    }

    pub(super) fn stash(&mut self, reply: Value) {
        if let Some(rid) = reply.get("id").and_then(Value::as_u64) {
            self.stashed.insert(rid, reply);
        }
    }

    fn host_reply(&mut self, id: &str, name: &str, v: &Value) -> Result<String, String> {
        if let Some(error) = v.pointer("/error/message").and_then(Value::as_str) {
            return Err(error.into());
        }
        let value = v.get("result").cloned().unwrap_or(Value::Null);
        if name == "define_function"
            && self.options.generated_tools
            && let Some(schema) = value.get("dynamic_function")
        {
            let fn_name = schema
                .pointer("/function/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            self.dynamic_tools
                .retain(|t| t["function"]["name"].as_str() != Some(fn_name));
            if self.dynamic_tools.len() < 16 {
                self.dynamic_tools.push(schema.clone());
            }
        }
        if name == "list_functions"
            && self.options.generated_tools
            && let Some(schemas) = value.as_array()
        {
            self.dynamic_tools = schemas.iter().take(16).cloned().collect();
        }
        let text = value
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| value.to_string());
        let shown: String = text.chars().take(6000).collect();
        self.tool_end(id, true, vec![Self::text_block(&shown)]);
        Ok(text)
    }
}
