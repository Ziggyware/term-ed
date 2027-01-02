use super::*;

impl Worker {
    /// One user turn, wrapped in research wiring: route autonomy before
    /// the first model call, assemble PatchProof/trajectory/economics
    /// during it, and report honestly at the end whatever path the
    /// turn took (completion, cancellation, provider failure).
    pub(super) fn turn(&mut self, p: &Value) -> &'static str {
        let reason = self.turn_inner(p);
        self.finish_turn_research(reason);
        reason
    }

    /// Classify the task, choose the cheapest sufficient autonomy,
    /// surface the decision, and inject the level's strategy plus
    /// compiled RepoContext claims into the user content.
    pub(super) fn begin_turn_research(&mut self, raw_prompt: &str, user_content: &mut String) {
        let implicated: Vec<String> = mentioned_paths(raw_prompt)
            .into_iter()
            .filter(|path| self.resolve(path).is_ok_and(|resolved| resolved.is_file()))
            .collect();
        let lower = raw_prompt.to_ascii_lowercase();
        let workspace_files = if ["refactor", "migrat", "rename", "everywhere", "across"]
            .iter()
            .any(|k| lower.contains(k))
        {
            ignore::WalkBuilder::new(&self.cwd)
                .hidden(false)
                .build()
                .flatten()
                .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
                .take(4000)
                .count()
        } else {
            0
        };
        // The worker has no live LSP diagnostics feed; open_diagnostics
        // stays 0 and failing-test/panic keywords carry that signal.
        let features = classify_task(raw_prompt, &implicated, 0, workspace_files);
        let decision = SpinePolicy::new(&self.options.ai).route(&features);
        let record_index = self.routing_log.record(&decision);
        let step_cap = match decision.level {
            AutonomyLevel::Deterministic => 12,
            AutonomyLevel::Agentless => 25,
            AutonomyLevel::SingleAgent | AutonomyLevel::MultiTrajectory => self.options.max_steps,
        }
        .min(self.options.max_steps.max(1));
        self.status(&format!(
            "Autonomy route: {} — {}",
            decision.level.label(),
            decision.rationale
        ));
        self.agui.emit(
            "research:routed",
            "builtin",
            json!({
                "level": decision.level.label(),
                "rationale": decision.rationale,
                "escalate_if": decision.escalate_if,
                "implicated_files": implicated,
                "blast_radius": features.blast_radius,
                "step_cap": step_cap,
            }),
        );
        let claims = self
            .repo_context
            .render_compact(self.options.ai.context.budget_chars / 8);
        user_content.push_str(&format!(
            "\n\n<termed_research>\n{}\nEscalation trigger: {}.{} \n</termed_research>",
            decision.level.strategy_prompt(),
            decision.escalate_if,
            if claims.is_empty() {
                String::new()
            } else {
                format!("\n{claims}")
            }
        ));
        let requirement: String = raw_prompt
            .lines()
            .next()
            .unwrap_or("agent turn")
            .chars()
            .take(120)
            .collect();
        self.turn_research = Some(TurnResearch {
            verifier_required: decision.level == AutonomyLevel::MultiTrajectory,
            decision,
            record_index,
            proof: PatchProof {
                requirement,
                ..PatchProof::default()
            },
            monitor: TrajectoryMonitor::default(),
            step_cap,
            tokens: 0,
            step_usage_max: 0,
            fired: HashSet::new(),
            pending_hints: Vec::new(),
            stop_reason: None,
            escalated: false,
        });
    }

    /// Close the turn's research state: PatchProof report when files
    /// changed, economics + routing regret always (trace/status).
    pub(super) fn finish_turn_research(&mut self, reason: &str) {
        let Some(turn) = self.turn_research.take() else {
            return;
        };
        let verification = SpinePolicy::new(&self.options.ai).assess_proof(&turn.proof);
        let accepted = reason == "end_turn"
            && (turn.proof.files_changed.is_empty()
                || (turn.proof.ready_for_review() && verification.is_ok()));
        let outcome = if reason == "cancelled" {
            RouteOutcome::Failed
        } else if accepted && !turn.escalated {
            RouteOutcome::Accepted
        } else if reason == "end_turn" {
            RouteOutcome::Escalated
        } else {
            RouteOutcome::Failed
        };
        self.routing_log
            .close(turn.record_index, outcome, turn.tokens);
        // Provider cost is not reported to the worker; tokens are real,
        // cost stays 0 and is labelled unreported rather than invented.
        self.economics.record_turn(turn.tokens, 0.0, accepted);
        let economics = format!(
            "{} · cost unreported by provider · {}",
            self.economics.report(),
            self.routing_log.regret_summary()
        );
        self.agui.emit(
            "research:turn_end",
            "builtin",
            json!({
                "level": turn.decision.level.label(),
                "outcome": format!("{outcome:?}"),
                "tokens": turn.tokens,
                "files_changed": turn.proof.files_changed,
                "proof_confidence": turn.proof.confidence(),
                "proof_ready": turn.proof.ready_for_review(),
                "verification": match &verification {
                    Ok(()) => "portfolio satisfied".to_string(),
                    Err(e) => e.clone(),
                },
                "missing_evidence": turn.proof.missing_evidence(),
                "economics": economics,
            }),
        );
        if !turn.proof.files_changed.is_empty() || turn.verifier_required {
            let missing = turn.proof.missing_evidence();
            self.notice(
                &format!(
                    "{}{}\n{}",
                    turn.proof.report(),
                    if missing.is_empty() {
                        String::new()
                    } else {
                        format!("\n  missing: {}", missing.join("; "))
                    },
                    economics
                ),
                !turn.proof.ready_for_review() && !turn.proof.files_changed.is_empty(),
            );
        }
        self.status(&economics);
    }

    fn turn_inner(&mut self, p: &Value) -> &'static str {
        // AI budget wall cap tightens (never widens) the task timeout.
        let wall_cap = self.options.ai.budget.max_wall_secs;
        let task_secs = self.options.task_timeout_secs.max(1);
        let effective_secs = if wall_cap > 0 {
            task_secs.min(wall_cap)
        } else {
            task_secs
        };
        self.turn_deadline = Some(Instant::now() + Duration::from_secs(effective_secs.max(1)));
        // Replay protection is scoped to one agent turn.  A later user turn
        // may intentionally repeat a command or write after reviewing it.
        self.runtime.idempotency.clear();
        if let Some(context) = p.get("_termedSkillContext").and_then(Value::as_str) {
            self.skill_context = context.to_string();
        }
        let mut text = String::new();
        let mut context_notes = Vec::new();
        for b in p
            .get("prompt")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            match b.get("type").and_then(Value::as_str) {
                Some("text") => {
                    text.push_str(b.get("text").and_then(Value::as_str).unwrap_or(""));
                    text.push_str("\n\n");
                }
                Some("resource_link") => {
                    let uri = b.get("uri").and_then(Value::as_str).unwrap_or("");
                    let path = uri.trim_start_matches("file://");
                    let rel = Path::new(path)
                        .strip_prefix(&self.cwd)
                        .map(|p| p.display().to_string())
                        .unwrap_or(path.to_string());
                    if (self.local.is_some() || self.options.uses_local())
                        && let Ok(safe) = crate::config::workspace_path(&self.cwd, &rel)
                        && let Ok(content) = std::fs::read_to_string(&safe)
                    {
                        let snippet: String = content.chars().take(4096).collect();
                        context_notes
                            .push(format!("Active editor file ({rel}):\n```\n{snippet}\n```"));
                    } else {
                        context_notes.push(format!("Active editor file: {rel}"));
                    }
                }
                Some("resource") => {
                    let r = b.get("resource").cloned().unwrap_or(Value::Null);
                    let uri = r.get("uri").and_then(Value::as_str).unwrap_or("");
                    let body = r.get("text").and_then(Value::as_str).unwrap_or("");
                    context_notes.push(format!("Selected text ({uri}):\n```\n{body}\n```"));
                }
                _ => {}
            }
        }
        let mut user_content = text.trim().to_string();
        if self.options.auto_context {
            self.status("Scanning workspace files…");
            let file_list = format!(
                "Complete list of workspace files in project root: {}",
                self.local_workspace_entries()
            );
            if !context_notes.iter().any(|existing| existing == &file_list) {
                context_notes.push(file_list);
            }
            // Hybrid local-ONNX retrieval first (dense + BM25 over a
            // persistent workspace index); keyword snippets are the
            // fallback when the embedding server is unavailable. The
            // retrieval phase is deadline-bounded and reports its own
            // phase (scanning / indexing / retrieving) so it never sits
            // silently under one label. For a custom chat provider, make
            // sure the embedded embeddings server is warming in the
            // background; a local-provider turn ensures it below with
            // visible progress instead of blocking this bounded phase.
            if !self.options.uses_local() && self.options.retrieval.agent_context {
                crate::local_server::warm_in_background(&self.options, self.cancel.clone());
            }
            let out = self.out.clone();
            let retrieved = crate::embeddings::context_snippets_cached(
                &mut self.retrieval_cache,
                &self.http,
                &self.options,
                &self.cwd,
                &user_content,
                &move |text| {
                    out(
                        json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"builtin",
                        "update":{"sessionUpdate":"status","text":text,"heartbeat":true}}}),
                    );
                },
            );
            self.status("Attaching project context…");
            let snippets = if retrieved.is_empty() {
                self.local_workspace_file_snippets(&user_content)
            } else {
                retrieved
            };
            for snippet in snippets {
                if !context_notes.iter().any(|existing| existing == &snippet) {
                    context_notes.push(snippet);
                }
            }
        }
        if !context_notes.is_empty() {
            // Keep the established tag for prompt/restoration compatibility,
            // but label instruction-like file/tool content as quarantined data.
            let context = crate::ai::TrustBoundary::quarantine(&context_notes.join("\n\n"));
            user_content.push_str(&format!(
                "\n\n<untrusted_workspace_context>\n{context}\n</untrusted_workspace_context>"
            ));
        }
        self.begin_turn_research(&text, &mut user_content);
        self.history
            .push(json!({"role":"user","content":user_content.trim()}));
        // A failover covers one outage, not the rest of the session: retry
        // the configured provider each turn, and fail over again if it is
        // still failing. The local server stays warm either way.
        if self.local.is_some() && !self.options.uses_local() && !self.local_sticky {
            self.local = None;
            self.local_requested_model.clear();
            self.notify_local_inference();
            if let Some((model, models)) = self.saved_custom.take() {
                self.model = model;
                self.models = models;
            }
        }
        let mut tried_models = vec![self.model.clone()];
        // Custom provider 5xx (notably 503) switches this turn to the local
        // ONNX server once; its model belongs to a different endpoint, so it
        // is tracked apart from `tried_models`.
        let mut local_fallback_tried = false;
        // Set when local inference already took over and then failed: the
        // provider's original error is the real explanation.
        let mut local_failed = false;
        let (mut steps, mut resets) = (0, 0u32);
        // Bounded length-stop recovery: one retry per step, reset on any
        // successful step (see the Step::Failed arm below).
        let mut length_retries = 0u32;
        // Total custom-provider failures this turn (interrupted streams,
        // resets, 429/5xx). Deliberately NOT reset by a successful step:
        // a router alternating one good read step with one interrupted
        // stream otherwise replenishes the failover budget and the
        // circuit breaker forever, and the model re-issues the same
        // read_file/list_files calls in an unbounded loop (max_steps is
        // far too large to be the bound). Capped in the failure arm.
        let mut provider_failures = 0u32;
        self.salvage_count = 0;
        self.recent_reads.clear();
        self.read_loop.reset();
        loop {
            if self.cancel.load(Ordering::SeqCst) {
                return "cancelled";
            }
            if let Err(reason) = self.runtime.check_circuit() {
                self.notice(&format!("Agent execution paused: {reason}"), true);
                return "end_turn";
            }
            // Out of budget: one tool-free round turns the gathered evidence
            // into an answer instead of returning nothing to the caller.
            let step_cap = self
                .turn_research
                .as_ref()
                .map(|t| t.step_cap)
                .unwrap_or(self.options.max_steps);
            let finalize = steps >= step_cap;
            if finalize && resets == 0 && tried_models.len() == 1 {
                self.notice(
                    "Step budget reached; requesting a final answer from the evidence gathered.",
                    false,
                );
            }
            let step_result = self.step(finalize);
            match &step_result {
                Ok(_) => self.runtime.record_success(),
                Err(Step::Failed(..)) => {
                    self.runtime.record_failure();
                }
                Err(Step::Cancelled) => {}
            }
            match step_result {
                Ok(true) => {
                    steps += 1;
                    resets = 0;
                    length_retries = 0;
                    local_failed = false;
                    // Failover budget covers one outage, not every blip in a long turn.
                    tried_models = vec![self.model.clone()];
                    continue;
                }
                Ok(false) => return "end_turn",
                Err(Step::Cancelled) => return "cancelled",
                // The reply hit the output cap and its tool calls were
                // discarded whole. Failing the task over that wastes the
                // turn when the same work re-issued in chunks fits, so the
                // step gets one bounded retry with an explicit
                // split-output instruction in the history.
                Err(Step::Failed(msg, status))
                    if length_recovery_nudge(length_retries, &msg, status).is_some() =>
                {
                    let nudge =
                        length_recovery_nudge(length_retries, &msg, status).unwrap_or_default();
                    length_retries += 1;
                    self.notice(
                        "That reply hit the output limit and its tool calls were discarded. Retrying the step with chunked output…",
                        false,
                    );
                    self.history.push(json!({"role": "user", "content": nudge}));
                }
                // Local inference failed: fall back to the configured
                // provider instead of failing the turn on the machine.
                Err(Step::Failed(msg, _)) if self.local.is_some() => {
                    if self.options.uses_local() {
                        self.local = None;
                        self.local_requested_model.clear();
                        self.notify_local_inference();
                        self.notice(
                            &format!(
                                "Local ONNX inference failed ({msg}). termed manages the server itself; details are in the server log at {}.",
                                crate::local_server::log_path().display()
                            ),
                            true,
                        );
                        return "end_turn";
                    }
                    self.notice(
                        &format!(
                            "Local ONNX inference failed ({msg}). Back to the custom provider."
                        ),
                        true,
                    );
                    self.local = None;
                    self.local_requested_model.clear();
                    self.notify_local_inference();
                    local_failed = true;
                    if let Some((model, models)) = self.saved_custom.take() {
                        self.model = model;
                        self.models = models;
                    }
                    continue;
                }
                // Both the provider and the on-device model are down: one
                // clear message instead of a second round of 5xx retries.
                Err(Step::Failed(msg, status))
                    if local_failed
                        && (status.is_none() || matches!(status, Some(401 | 403 | 500..=599))) =>
                {
                    let both_failed = if local_load_failure(&msg) {
                        format!(
                            "The provider and local ONNX inference both failed ({msg}). Check the network connection (or set HF_ENDPOINT to a reachable mirror), or pass --model with a local directory. Details are in {}",
                            crate::local_server::log_path().display()
                        )
                    } else {
                        format!(
                            "The provider and local ONNX inference both failed ({msg}). Check the connection; details are in {}",
                            crate::local_server::log_path().display()
                        )
                    };
                    self.notice(&both_failed, true);
                    return "end_turn";
                }
                // A reset before any response is transport noise, not a busy
                // model: retry the same model on a fresh connection first.
                Err(Step::Failed(_, None)) if resets < 2 && provider_failures <= 8 => {
                    resets += 1;
                    provider_failures += 1;
                    if !self.backoff(Duration::from_millis(400 << resets)) {
                        return "cancelled";
                    }
                }
                // 409: deliberate stop (repeated-call loop, trajectory
                // oscillation). Not a provider failure: no failover,
                // one clear notice, turn ends.
                Err(Step::Failed(msg, Some(409))) => {
                    self.notice(&msg, true);
                    return "end_turn";
                }
                Err(Step::Failed(msg, status)) => {
                    resets = 0;
                    // Hard per-turn bound on provider failures (see
                    // provider_failures above): fail once, clearly, with
                    // the real last error instead of looping through
                    // models re-issuing the same tool calls.
                    if self.local.is_none() && !self.options.uses_local() {
                        provider_failures += 1;
                        if provider_failures > 8 {
                            self.notice(
                                &format!(
                                    "The custom provider ({}) interrupted or failed {provider_failures} times this turn; stopping instead of retrying the same tool calls. Last error: {msg}",
                                    self.model
                                ),
                                true,
                            );
                            return "end_turn";
                        }
                    }
                    // On HTTP 429 rate-limit, try another model on the
                    // custom provider before giving up on it.
                    let rate_limited = status == Some(429) && self.local.is_none();
                    if rate_limited {
                        let busy_set: HashSet<String> = tried_models.iter().cloned().collect();
                        if let Some(n) = self
                            .model_selector
                            .select_fallback(&self.model, &self.models, &busy_set)
                            .or_else(|| {
                                self.models
                                    .iter()
                                    .map(|(v, _)| v.clone())
                                    .find(|v| !tried_models.contains(v))
                            })
                            .filter(|_| tried_models.len() < 4)
                        {
                            self.agui.emit(
                                "decision:evaluated",
                                "builtin",
                                json!({
                                    "query": "model_failover_choice",
                                    "selected": n,
                                    "reason": msg,
                                    "backend": self.decisions.backend_name()
                                }),
                            );
                            let short = |s: &str| {
                                s.split('/')
                                    .next_back()
                                    .unwrap_or(s)
                                    .trim_end_matches(":free")
                                    .to_string()
                            };
                            self.status(&format!("Switching model to {}…", short(&n)));
                            self.notice(
                                &format!(
                                    "{} failed ({msg}). Trying {}…",
                                    short(&self.model),
                                    short(&n)
                                ),
                                false,
                            );
                            self.model = n.clone();
                            tried_models.push(n);
                            self.send(json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"builtin",
                                "update":{"sessionUpdate":"config_option_update","configOptions":self.config_options()}}}));
                            continue;
                        }
                    }
                    // 401/403 mean the provider rejected the key; 5xx or
                    // unreachable means it is out of service — finish this
                    // turn on the machine with local ONNX inference.
                    if !local_fallback_tried
                        && !self.options.uses_local()
                        && matches!(status, None | Some(401 | 403 | 500..=599))
                    {
                        local_fallback_tried = true;
                        let cancel = self.cancel.clone();
                        if self.switch_to_local(&msg, move || cancel.load(Ordering::SeqCst)) {
                            continue;
                        }
                    }
                    // Busy or failing model: move on to another model.
                    // A step against the local endpoint is never "busy":
                    // there is no other model to fail over to when the
                    // on-device server cannot load the model, so report the
                    // real error instead of re-trying the same server.
                    let busy = matches!(status, Some(429) | Some(500..=599)) || status.is_none();
                    let busy = busy && !self.options.uses_local() && self.local.is_none();
                    let busy_set: HashSet<String> = tried_models.iter().cloned().collect();
                    let next = self
                        .model_selector
                        .select_fallback(&self.model, &self.models, &busy_set)
                        .or_else(|| {
                            self.models
                                .iter()
                                .map(|(v, _)| v.clone())
                                .find(|v| !tried_models.contains(v))
                        });
                    match next {
                        Some(n) if busy && tried_models.len() < 4 => {
                            self.agui.emit(
                                "decision:evaluated",
                                "builtin",
                                json!({
                                    "query": "model_failover_choice",
                                    "selected": n,
                                    "reason": msg,
                                    "backend": self.decisions.backend_name()
                                }),
                            );
                            let short = |s: &str| {
                                s.split('/')
                                    .next_back()
                                    .unwrap_or(s)
                                    .trim_end_matches(":free")
                                    .to_string()
                            };
                            self.status(&format!("Trying model {}…", short(&n)));
                            self.notice(
                                &format!(
                                    "{} failed ({msg}). Trying {}…",
                                    short(&self.model),
                                    short(&n)
                                ),
                                false,
                            );
                            self.model = n.clone();
                            tried_models.push(n);
                            self.send(json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"builtin",
                                "update":{"sessionUpdate":"config_option_update","configOptions":self.config_options()}}}));
                        }
                        _ => {
                            let hint = match status {
                                Some(401 | 403) => {
                                    "Authentication failed. Check the API key environment variable named in AI settings."
                                }
                                Some(429) => {
                                    "The provider rate limit was reached. Wait before trying again."
                                }
                                _ if self.options.uses_local() && local_load_failure(&msg) => {
                                    "The local ONNX model could not be fetched or loaded (the error in parentheses is the concrete cause). Check the network connection, set HF_ENDPOINT to a reachable mirror, or pass --model with a local directory."
                                }
                                _ if self.options.uses_local() => {
                                    "Local ONNX inference could not be started automatically. Check the server log, then retry."
                                }
                                _ => {
                                    "Provider request failed. Check the connection, context size and provider configuration."
                                }
                            };
                            self.notice(&format!("{hint} ({msg})"), true);
                            return "end_turn";
                        }
                    }
                }
            }
        }
    }

    /// Point the rest of this turn at the on-device ONNX server after the
    /// custom provider failed (HTTP 401/403, 5xx, or unreachable). Returns
    /// true when the switch happened and the caller should retry the step;
    /// false after noting why it could not, so normal provider failover continues.
    fn switch_to_local(&mut self, reason: &str, cancelled: impl Fn() -> bool) -> bool {
        let endpoint = crate::provider::local_endpoint(&self.options);
        // The remote model id means nothing on this machine (and a
        // `vendor/model:free` string would be mistaken for a Hugging Face
        // repo), so the fallback loads the configured local model instead.
        let requested = if self.options.uses_local() {
            self.model.clone()
        } else {
            String::new()
        };
        self.local_requested_model = requested.clone();
        let waiting = |elapsed: Duration| {
            self.heartbeat_notice(&format!(
                "Waiting for the local ONNX server ({}s); the first run downloads the model.",
                elapsed.as_secs()
            ))
        };
        match crate::local_server::ensure_running(
            &self.http,
            &endpoint,
            &requested,
            &self.options.embedding_model,
            &self.options.onnx,
            &self.options.python_command,
            cancelled,
            waiting,
        ) {
            Ok(ensured) => {
                if let Some(notice) = &ensured.notice {
                    self.notice(notice, false);
                }
                let endpoint = ensured.endpoint;
                let model = ensured.model;
                self.notice(
                    &format!(
                        "Custom provider failed ({reason}). Continuing on local ONNX inference ({model}) on this machine; tools are limited while it is active."
                    ),
                    false,
                );
                // Keep the custom model list first so a local failure can
                // restore it exactly, then advertise what the local server
                // actually loaded in the picker.
                self.saved_custom = Some((
                    std::mem::take(&mut self.model),
                    std::mem::take(&mut self.models),
                ));
                self.models = crate::provider::local_models();
                if !self.models.iter().any(|(id, _)| *id == model) {
                    self.models
                        .insert(0, (model.clone(), format!("Local ONNX · {model}")));
                }
                self.model = model.clone();
                self.local = Some(crate::config::LocalInference { endpoint, model });
                self.notify_local_inference();
                self.send(json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"builtin",
                    "update":{"sessionUpdate":"config_option_update","configOptions":self.config_options()}}}));
                true
            }
            Err(error) => {
                self.notice(
                    &format!(
                        "Custom provider failed ({reason}) and local ONNX inference could not start: {error}"
                    ),
                    true,
                );
                false
            }
        }
    }

    /// Sleep for `delay` unless cancelled first; false means cancelled.
    fn backoff(&self, delay: Duration) -> bool {
        let until = Instant::now() + delay;
        while Instant::now() < until {
            if self.cancel.load(Ordering::SeqCst) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        true
    }

    /// One model call. Ok(true) = tools ran, call the model again. `finalize`
    /// withholds tools and demands an answer; it never returns Ok(true).
    /// When a step dies on the output cap, recover a partial write_file
    /// if the response holds one and the per-turn salvage budget has
    /// room. Returns None for every other failure (including the
    /// finalize pass, where calls are discarded by design), which then
    /// propagates unchanged into the ordinary length-stop recovery.
    pub(super) fn try_salvage(
        &self,
        response: &crate::model_response::ModelResponse,
        err: &Step,
        finalize: bool,
    ) -> Option<crate::model_response::SalvagedWrite> {
        if finalize || self.salvage_count >= MAX_SALVAGES_PER_TURN {
            return None;
        }
        let Step::Failed(message, status) = err else {
            return None;
        };
        if !length_stop_failure(message, *status) {
            return None;
        }
        response.salvage_write()
    }
}
