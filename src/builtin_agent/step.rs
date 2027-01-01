use super::*;

impl Worker {
    pub(super) fn step(&mut self, finalize: bool) -> Result<bool, Step> {
        if self.options.uses_local() && self.local.is_none() {
            let endpoint = crate::provider::local_endpoint(&self.options);
            self.local_requested_model = self.model.clone();
            let cancel = self.cancel.clone();
            let out = self.out.clone();
            self.status("Starting local ONNX server on this machine…");
            let waiting = move |elapsed: Duration| {
                let title = format!(
                    "Waiting for the local ONNX server ({}s); the first run downloads the model.",
                    elapsed.as_secs()
                );
                out(
                    json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"builtin",
                    "update":{"sessionUpdate":"status","text":title,"heartbeat":true}}}),
                );
                out(
                    json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"builtin",
                    "update":{"sessionUpdate":"notice","severity":"info","title":title,"heartbeat":true}}}),
                );
            };
            let ensured = crate::local_server::ensure_running(
                &self.http,
                &endpoint,
                &self.model,
                &self.options.embedding_model,
                &self.options.onnx,
                &self.options.python_command,
                move || cancel.load(Ordering::SeqCst),
                waiting,
            )
            .map_err(|e| Step::Failed(e, Some(503)))?;
            if let Some(notice) = &ensured.notice {
                self.notice(notice, false);
            }
            self.local = Some(crate::config::LocalInference {
                endpoint: ensured.endpoint,
                model: ensured.model.clone(),
            });
            self.model = ensured.model;
            self.notify_local_inference();
        }
        if self.model.is_empty() {
            self.status("Discovering available models from provider…");
            self.models = custom_models(&self.http, &self.options)?;
            self.model = self.models[0].0.clone();
        }
        if finalize && self.history.last().is_none_or(|m| m["role"] != "user") {
            self.history.push(json!({"role":"user","content":"Your step budget is exhausted and tools are now unavailable. Using only the evidence already gathered above, give your final answer now. State explicitly what you could not inspect or verify."}));
        }
        if !finalize {
            self.check_external_changes();
        }
        if let Some(turn) = &mut self.turn_research {
            turn.step_usage_max = 0;
        }
        let system = self.system_prompt();
        compact_history(&mut self.history, system.len(), &self.options);
        let schemas = self.cached_tools_schema();
        // On-device models are slow and do not need provider extensions;
        // keep the stream plain and the answer short enough to arrive.
        let max_tokens = if self.local.is_some() {
            self.options.max_output_tokens.min(LOCAL_MAX_OUTPUT_TOKENS)
        } else {
            self.options.max_output_tokens
        };
        // Serialize the request directly from borrowed values: no deep
        // clone of the history into a messages array and no second
        // whole-body Value to re-serialize. Field presence and values are
        // exactly what the previous body Value produced.
        let mut body = String::with_capacity(system.len() + self.history.len() * 512 + 1024);
        body.push_str("{\"model\":");
        body.push_str(&serde_json::to_string(&self.model).unwrap_or_default());
        body.push_str(",\"messages\":[{\"role\":\"system\",\"content\":");
        body.push_str(&serde_json::to_string(&system).unwrap_or_default());
        body.push('}');
        for message in &self.history {
            body.push(',');
            body.push_str(&message.to_string());
        }
        body.push_str("],\"max_tokens\":");
        body.push_str(&max_tokens.to_string());
        body.push_str(",\"stream\":true");
        if self.local.is_some() {
            // Local sampling is configured in settings (agent.onnx): send it
            // explicitly instead of relying on server defaults.
            let o = &self.options.onnx;
            // Ordinary turns retain the configured sampling distribution;
            // finalization is deterministic so the evidence summary does not
            // introduce avoidable variation.
            let sampling = crate::ai::AdaptiveSampler::new(o).for_step(
                finalize,
                0.0,
                if finalize { 1.0 } else { 0.0 },
            );
            body.push_str(&crate::ai::AdaptiveSampler::request_fields(&sampling));
            body.push_str(&format!(
                ",\"repetition_penalty\":{},\"frequency_penalty\":{},\"presence_penalty\":{}",
                o.repetition_penalty, o.frequency_penalty, o.presence_penalty
            ));
            if let Some(seed) = o.seed {
                body.push_str(&format!(",\"seed\":{seed}"));
            }
        }
        if self.local.is_none() {
            body.push_str(",\"stream_options\":{\"include_usage\":true}");
        }
        // Some providers reject an empty tools array, so omit the key instead.
        // Local ONNX inference uses <tool_call> tags rather than schema arrays.
        if !finalize && !schemas.is_empty() && self.local.is_none() {
            body.push_str(",\"tools\":");
            body.push_str(&serde_json::to_string(schemas.as_slice()).unwrap_or_default());
        }
        body.push('}');
        if body.len() > 480 * 1024 {
            return Err(Step::Failed("Context exceeds the safe request budget. Split this task or shorten instructions/attached skills; no instructions or current objective were silently removed.".into(), Some(413)));
        }
        let (endpoint, key, source_label) = match &self.local {
            // The local ONNX server needs no credentials and takes the model
            // id it advertised.
            Some(local) => (local.endpoint.clone(), Ok::<_, String>(None), "Local ONNX"),
            None => {
                let endpoint = crate::provider::endpoint(&self.options);
                let key = crate::provider::authorization(&self.options, &endpoint);
                let label = if self.options.uses_local() {
                    "Local ONNX"
                } else {
                    "Custom provider"
                };
                (endpoint, key, label)
            }
        };
        let key = key.map_err(|e| Step::Failed(e, Some(401)))?;
        let body_chars = body.len();
        self.status(&format!(
            "Querying {source_label} ({}) — waiting for first token{}…",
            self.model,
            if self.local.is_some() && body_chars >= 1024 {
                format!(" (prompt ~{} KB)", body_chars / 1024)
            } else {
                String::new()
            }
        ));
        // First-token watchdog: a silent server (still loading, model
        // downloading, generation queued behind another request, or a
        // wrong-role model) must not look like an indefinite spinner.
        // Escalate the status with elapsed time and likely causes every
        // 30s until the first content arrives; the stall timeout below
        // remains the hard bound.
        let first_token = Arc::new(AtomicBool::new(false));
        {
            let done = first_token.clone();
            let cancel = self.cancel.clone();
            let out = self.out.clone();
            let label = source_label.to_string();
            let model = self.model.clone();
            let stall_secs = self.options.stall_timeout_secs;
            // Local stalls are diagnosed from the server's own live
            // generation state (see describe_generation): each 30s
            // escalation is a fresh measurement, so a frozen token
            // count (wedged) reads differently from a rising one
            // (slow prefill / hidden <think> reasoning).
            let probe_endpoint = if self.local.is_some() {
                Some(endpoint.clone())
            } else {
                None
            };
            std::thread::spawn(move || {
                let started = Instant::now();
                let mut next = Duration::from_secs(30);
                while !done.load(Ordering::SeqCst) && !cancel.load(Ordering::SeqCst) {
                    if started.elapsed() >= next {
                        let text = format!(
                            "Still waiting for first token from {label} ({model}) — {}s. \
                             The server may still be loading/downloading the model, \
                             generation may be queued, or the configured model may be \
                             wrong for chat (Settings → Model). Giving up after {stall_secs}s \
                             of silence (stall timeout).",
                            started.elapsed().as_secs()
                        );
                        let text = match &probe_endpoint {
                            Some(ep) => format!("{text} {}", format_local_diagnostics(ep)),
                            None => text,
                        };
                        out(
                            json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"builtin",
                            "update":{"sessionUpdate":"status","text":text,"heartbeat":true}}}),
                        );
                        next += Duration::from_secs(30);
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
            });
        }
        // Any exit from this step stops the watchdog.
        struct FirstTokenGuard(Arc<AtomicBool>);
        impl Drop for FirstTokenGuard {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let _first_token_guard = FirstTokenGuard(first_token.clone());
        let request_started = Instant::now();
        let clean = |s: &str| crate::provider::sanitize(s, key.as_ref());
        let stall = self.options.stall_timeout_secs;
        let mut request = self
            .http
            .post(format!("{endpoint}/chat/completions"))
            .config()
            // Streams keep each read short; only a silent upstream trips the
            // idle bound. The task budget caps the call. Redirects are never
            // followed with a request body (and never with credentials).
            .timeout_per_read((stall > 0).then(|| Duration::from_secs(stall)))
            .timeout_per_call(Some(self.call_timeout()))
            .max_redirects(0)
            .build()
            .header("Content-Type", "application/json")
            .header("HTTP-Referer", "https://github.com/Ziggyware/termed")
            .header("X-Title", "termed");
        if let Some(key) = &key {
            request = request.header("Authorization", format!("Bearer {}", key.expose()));
        }
        let resp = request.send(body).map_err(|e| {
            if stall > 0 && request_started.elapsed() >= Duration::from_secs(stall) {
                let diag = if self.local.is_some() {
                    format!(" {}", format_local_diagnostics(&endpoint))
                } else {
                    String::new()
                };
                Step::Failed(
                    format!(
                        "No response from {source_label} ({}) for {stall}s — stall \
                         timeout. The server may still be loading/downloading the \
                         model, or the configured model may be wrong for chat \
                         (Settings → Model; embedding models cannot generate). \
                         Raise Settings → Stall timeout if first runs are slow.{diag}",
                        self.model
                    ),
                    None,
                )
            } else {
                Step::Failed(clean(&e.to_string()), None)
            }
        })?;
        let status = resp.status().as_u16();
        if status != 200 {
            let mut text = String::new();
            let _ = resp
                .into_body()
                .into_reader()
                .take(16 * 1024)
                .read_to_string(&mut text);
            let message = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| {
                    v.pointer("/error/message")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_else(|| format!("HTTP {status}"));
            return Err(Step::Failed(clean(&message), Some(status)));
        }
        // Some OpenAI-compatible gateways ignore `stream: true` and return a
        // complete JSON response. Apply the same safety checks as for SSE.
        let is_json = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| {
                let media_type = v.split(';').next().unwrap_or("").trim();
                media_type.eq_ignore_ascii_case("application/json")
                    || media_type.to_ascii_lowercase().ends_with("+json")
            });
        let mut response = crate::model_response::ModelResponse::default();
        response.allow_truncation(self.local.is_some());
        let mut reader = BufReader::new(resp.into_body().into_reader());
        let save_partial_on_cancel =
            |history: &mut Vec<Value>, resp: &crate::model_response::ModelResponse| {
                let partial = resp.partial_content().trim_end();
                if !partial.trim().is_empty() {
                    history.push(json!({
                        "role": "assistant",
                        "content": format!("{partial}\n[generation stopped before completion]")
                    }));
                }
            };
        let mut salvaged_write: Option<crate::model_response::SalvagedWrite> = None;
        if is_json {
            let mut text = String::new();
            std::io::Read::take(&mut reader, 2 * 1024 * 1024 + 1)
                .read_to_string(&mut text)
                .map_err(|_| {
                    Step::Failed(
                        "Connection lost while reading a model response".into(),
                        None,
                    )
                })?;
            if text.len() > 2 * 1024 * 1024 {
                return Err(Step::Failed(
                    "Model response exceeded its size limit".into(),
                    Some(502),
                ));
            }
            if self.cancel.load(Ordering::SeqCst) {
                save_partial_on_cancel(&mut self.history, &response);
                return Err(Step::Cancelled);
            }
            let value: Value = serde_json::from_str(&text)
                .map_err(|_| Step::Failed("Malformed model JSON response".into(), Some(502)))?;
            if let Err(e) = self.accept_model_event(&mut response, &value, key.as_ref()) {
                match self.try_salvage(&response, &e, finalize) {
                    Some(w) => salvaged_write = Some(w),
                    None => return Err(e),
                }
            }
        } else {
            let mut bytes = 0;
            let mut last_data = Instant::now();
            loop {
                if self.cancel.load(Ordering::SeqCst) {
                    save_partial_on_cancel(&mut self.history, &response);
                    return Err(Step::Cancelled);
                }
                let mut line = String::new();
                let read = std::io::Read::take(&mut reader, 512 * 1024 + 1)
                    .read_line(&mut line)
                    .map_err(|_| {
                        save_partial_on_cancel(&mut self.history, &response);
                        if stall > 0 && last_data.elapsed() >= Duration::from_secs(stall) {
                            let diag = if self.local.is_some() {
                                format!(
                                    " Received {bytes} stream bytes so far. {}",
                                    format_local_diagnostics(&endpoint)
                                )
                            } else {
                                format!(" Received {bytes} stream bytes so far.")
                            };
                            Step::Failed(
                                format!(
                                    "No data from {source_label} ({}) for {stall}s — \
                                     stall timeout. The server may still be \
                                     loading/downloading the model, or the configured \
                                     model may be wrong for chat (Settings → Model; \
                                     embedding models cannot generate). Raise \
                                     Settings → Stall timeout if first runs are slow.{diag}",
                                    self.model
                                ),
                                None,
                            )
                        } else {
                            Step::Failed(
                                "Connection lost while reading a model response".into(),
                                None,
                            )
                        }
                    })?;
                if read > 0 {
                    last_data = Instant::now();
                }
                if self.cancel.load(Ordering::SeqCst) {
                    save_partial_on_cancel(&mut self.history, &response);
                    return Err(Step::Cancelled);
                }
                if read == 0 {
                    break;
                }
                bytes += read;
                if read > 512 * 1024 || bytes > 2 * 1024 * 1024 {
                    return Err(Step::Failed(
                        "Model stream exceeded its size limit".into(),
                        Some(502),
                    ));
                }
                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                let data = data.trim();
                if data == "[DONE]" {
                    response.done();
                    break;
                }
                let value: Value = serde_json::from_str(data)
                    .map_err(|_| Step::Failed("Malformed model stream event".into(), Some(502)))?;
                if let Err(e) = self.accept_model_event(&mut response, &value, key.as_ref()) {
                    match self.try_salvage(&response, &e, finalize) {
                        Some(w) => {
                            salvaged_write = Some(w);
                            break;
                        }
                        None => return Err(e),
                    }
                }
                if !response.partial_content().trim().is_empty() {
                    first_token.store(true, Ordering::SeqCst);
                }
            }
        }
        let truncated = response.was_truncated();
        let (content, mut calls) = if let Some(w) = &salvaged_write {
            // The reply died on the output cap mid-write_file: execute
            // the partial write through the normal governed path, then
            // (below, after its result) instruct the model to continue
            // the file with append_file from the exact saved tail.
            self.salvage_count += 1;
            (
                response.partial_content().to_string(),
                vec![(
                    String::new(),
                    "write_file".to_string(),
                    json!({"path": w.path, "content": w.content}).to_string(),
                )],
            )
        } else {
            response
                .finish()
                .map_err(|e| Step::Failed(clean(&e.message), Some(e.status)))?
        };
        if truncated && self.local.is_some() {
            self.notice(
                "The local model reached its output limit; the answer is cut short. Raise the model output budget or ask for a smaller step.",
                false,
            );
        }
        if finalize {
            if content.trim().is_empty() {
                // A local answer cut off before its first token is still the
                // budget ending the turn, not the provider failing.
                if truncated {
                    return Ok(false);
                }
                return Err(Step::Failed(
                    "Model kept calling tools after its step budget".into(),
                    Some(502),
                ));
            }
            calls.clear();
        }
        crate::model_response::assign_tool_call_ids(
            &mut calls,
            &mut self.used_tool_ids,
            &mut self.next_tool_id,
        );
        let mut assistant = json!({"role":"assistant","content":content});
        if !calls.is_empty() {
            assistant["tool_calls"]=json!(calls.iter().map(|(id,name,args)|json!({"id":id,"type":"function","function":{"name":name,"arguments":args}})).collect::<Vec<_>>());
        }
        self.history.push(assistant);
        if calls.is_empty() {
            return Ok(false);
        }
        // delegate_task blocks until its worker finishes, so every delegation in
        // this response is dispatched before any is awaited: siblings run concurrently.
        let concurrent = crate::tool_bridge::tools(&self.options)
            .iter()
            .any(|t| t.name == "delegate_task");
        let mut results: Vec<Option<String>> = vec![None; calls.len()];
        let mut pending = HashMap::new();
        let mut repeat_overflow: Option<String> = None;
        for (i, (id, name, arguments)) in calls.iter().enumerate() {
            if self.cancel.load(Ordering::SeqCst) {
                return Err(Step::Cancelled);
            }
            let parsed = serde_json::from_str::<Value>(arguments)
                .ok()
                .filter(|v| v.is_object())
                .or_else(|| repair_tool_args(arguments));
            results[i] = Some(match parsed {
                Some(args) => {
                    if concurrent && name == "delegate_task" {
                        pending.insert(
                            self.host_send(id, name, &args),
                            (i, id.clone(), name.clone()),
                        );
                        continue;
                    }
                    // Identical read-only calls re-issued in a loop (the
                    // classic symptom of a provider/router interrupting
                    // streams so the model never trusts the result):
                    // answer repeats from the first result with an
                    // explicit note, and hard-stop the turn at the cap
                    // instead of executing the same read forever.
                    const READ_ONLY: [&str; 8] = [
                        "read_file",
                        "read_files",
                        "list_files",
                        "search",
                        "read_editor",
                        "outline",
                        "ai_nl_search",
                        "ai_root_cause",
                    ];
                    if READ_ONLY.contains(&name.as_str()) {
                        // Loop guard: only consecutive overlapping
                        // re-reads of the SAME file count. Different
                        // files, and non-overlapping sections of the
                        // same file, reset the streak and never trip.
                        for (file, start, end) in read_targets(name, &args) {
                            if let Some(reason) = self.read_loop.record(&file, start, end) {
                                repeat_overflow = Some(reason);
                            }
                        }
                        let key = format!("{name}:{args}");
                        if let Some((count, cached)) = self.recent_reads.get_mut(&key) {
                            *count += 1;
                            let count = *count;
                            format!(
                                "[termed] This exact {name} call already ran this turn (repeat #{count}); its result is unchanged and is repeated here. Do not call it again — use this result or take a different step.\n{cached}"
                            )
                        } else {
                            let out = self.run_tool(id, name, &args);
                            self.recent_reads.insert(key, (1, out.clone()));
                            out
                        }
                    } else {
                        // Any other tool may change the workspace; cached
                        // reads are no longer trustworthy.
                        self.recent_reads.clear();
                        self.read_loop.reset();
                        self.run_tool(id, name, &args)
                    }
                }
                _ => format!(
                    "Error: {name} requires valid JSON object arguments; nothing was executed. Check the parameter schema for {name} and retry."
                ),
            });
        }
        for (i, id, outcome) in self.host_await(pending) {
            results[i] = Some(self.tool_outcome(&id, outcome));
        }
        for ((id, _, _), result) in calls.iter().zip(results) {
            self.history.push(
                json!({"role":"tool","tool_call_id":id,"content":result.unwrap_or_default()}),
            );
        }
        // Trajectory/dual-control hints land after tool results so the
        // assistant -> tool -> user ordering stays provider-valid.
        let hints: Vec<String> = self
            .turn_research
            .as_mut()
            .map(|t| std::mem::take(&mut t.pending_hints))
            .unwrap_or_default();
        for hint in hints {
            self.history.push(json!({"role":"user","content":hint}));
        }
        if let Some(reason) = self
            .turn_research
            .as_ref()
            .and_then(|t| t.stop_reason.clone())
        {
            return Err(Step::Failed(
                format!(
                    "Trajectory monitor stopped the turn: {reason}. The edits so far are in the PatchProof report; re-send with a narrower task or review the oscillation manually."
                ),
                Some(409),
            ));
        }
        if let Some(reason) = repeat_overflow {
            // 409 = not a busy/provider failure: the turn loop ends it
            // with one clear notice instead of failing over and looping.
            return Err(Step::Failed(
                format!(
                    "Stopped a repeated-read loop: {reason} — the same data read over and over. This usually means the provider/router kept interrupting streams so the model never moved past the read. Check the provider connection, then re-send the task."
                ),
                Some(409),
            ));
        }
        if let Some(w) = salvaged_write {
            let tail_start = w
                .content
                .char_indices()
                .rev()
                .nth(39)
                .map(|(i, _)| i)
                .unwrap_or(0);
            let tail = &w.content[tail_start..];
            self.history.push(json!({"role":"user","content":format!(
                "[termed] The write_file call for {} hit the output limit and was cut off. The {} characters that arrived were saved to the file exactly as received; the saved content ends with: …{tail}\nContinue the file with append_file, starting from precisely that point — do not repeat anything already saved, and keep each append_file chunk under ~6,000 characters.",
                w.path, w.chars
            )}));
            self.notice(
                &format!(
                    "Output limit cut off the write of {}; the partial file ({} chars) was saved and will be continued with append_file.",
                    w.path, w.chars
                ),
                false,
            );
        }
        Ok(true)
    }

    fn accept_model_event(
        &mut self,
        response: &mut crate::model_response::ModelResponse,
        value: &Value,
        key: Option<&crate::credentials::Secret>,
    ) -> Result<(), Step> {
        let update = response.push(value).map_err(|e| {
            Step::Failed(crate::provider::sanitize(&e.message, key), Some(e.status))
        })?;
        if let Some(used) = update.used {
            if let Some(turn) = &mut self.turn_research
                && used > turn.step_usage_max
            {
                turn.tokens += used - turn.step_usage_max;
                turn.step_usage_max = used;
            }
            self.update(json!({"sessionUpdate":"usage_update","used":used,"size":0,"cost":{"amount":0,"currency":"USD"}}));
        }
        if let Some(reasoning) = update.reasoning {
            self.update(json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":reasoning}}));
        }
        if let Some(content) = update.content {
            self.update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":content}}));
        }
        Ok(())
    }
}
