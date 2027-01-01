use super::*;

impl Worker {
    pub(super) fn ai_plan(&mut self, id: &str, a: &Value) -> Result<String, String> {
        self.tool_start(id, "Validate AI task plan", "other", None);
        let result = (|| -> Result<Value, String> {
            let nodes = a
                .get("nodes")
                .cloned()
                .ok_or_else(|| "ai_plan requires a nodes array".to_string())?;
            let plan = crate::ai::Plan::from_json(&json!({"nodes": nodes}))?;
            let levels = plan.levels()?;
            Ok(json!({"plan": plan.to_json(), "levels": levels}))
        })();
        match result {
            Ok(output) => {
                self.tool_end(id, true, vec![Self::text_block(&output.to_string())]);
                Ok(output.to_string())
            }
            Err(error) => Err(error),
        }
    }

    pub(super) fn ai_review(&mut self, id: &str, a: &Value) -> Result<String, String> {
        self.tool_start(id, "Adversarial diff review", "other", None);
        let result = (|| -> Result<Value, String> {
            let string = |key: &str| a.get(key).and_then(Value::as_str).unwrap_or("").to_string();
            let path = string("path");
            if path.trim().is_empty() || path.len() > 1024 {
                return Err("ai_review requires a bounded path".into());
            }
            let report = crate::ai::ReviewReport::review_diff(
                &path,
                &string("old_text"),
                &string("new_text"),
            );
            Ok(json!(report))
        })();
        match result {
            Ok(output) => {
                self.tool_end(id, true, vec![Self::text_block(&output.to_string())]);
                Ok(output.to_string())
            }
            Err(error) => Err(error),
        }
    }

    pub(super) fn ai_redact(&mut self, id: &str, a: &Value) -> Result<String, String> {
        self.tool_start(id, "Redact sensitive text", "other", None);
        let result = (|| -> Result<Value, String> {
            let text = a
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| "ai_redact requires text".to_string())?;
            if text.len() > 1024 * 1024 {
                return Err("ai_redact text exceeds 1 MiB".into());
            }
            let secrets: Vec<String> = a
                .get("secrets")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let secrets: Vec<&str> = secrets.iter().map(String::as_str).collect();
            Ok(json!(crate::ai::redact_text(text, &secrets)))
        })();
        self.ai_json_tool(id, result)
    }

    pub(super) fn ai_route(&mut self, id: &str, a: &Value) -> Result<String, String> {
        self.tool_start(id, "Route AI model", "other", None);
        let result = (|| -> Result<Value, String> {
            let profiles: Vec<crate::ai::ModelProfile> = serde_json::from_value(
                a.get("profiles")
                    .cloned()
                    .ok_or_else(|| "ai_route requires profiles".to_string())?,
            )
            .map_err(|e| format!("invalid model profiles: {e}"))?;
            let request: crate::ai::RoutingRequest = serde_json::from_value(
                a.get("request")
                    .cloned()
                    .ok_or_else(|| "ai_route requires a request".to_string())?,
            )
            .map_err(|e| format!("invalid routing request: {e}"))?;
            let current = a.get("current").and_then(Value::as_str);
            let decision = crate::ai::ModelRouter::route(&profiles, &request, current)?;
            Ok(json!(decision))
        })();
        self.ai_json_tool(id, result)
    }

    pub(super) fn ai_consensus(&mut self, id: &str, a: &Value) -> Result<String, String> {
        self.tool_start(id, "Resolve specialist consensus", "other", None);
        let result = (|| -> Result<Value, String> {
            let proposals: Vec<crate::ai::Proposal> = serde_json::from_value(
                a.get("proposals")
                    .cloned()
                    .ok_or_else(|| "ai_consensus requires proposals".to_string())?,
            )
            .map_err(|e| format!("invalid proposals: {e}"))?;
            let consensus = crate::ai::ConsensusResolver::resolve(&proposals)?;
            Ok(json!(consensus))
        })();
        self.ai_json_tool(id, result)
    }

    pub(super) fn ai_compact(&mut self, id: &str, a: &Value) -> Result<String, String> {
        self.tool_start(id, "Compact AI context", "other", None);
        let result = (|| -> Result<Value, String> {
            let messages: Vec<Value> = serde_json::from_value(
                a.get("messages")
                    .cloned()
                    .ok_or_else(|| "ai_compact requires messages".to_string())?,
            )
            .map_err(|e| format!("invalid messages: {e}"))?;
            let budget = a
                .get("budget_bytes")
                .and_then(Value::as_u64)
                .and_then(|value| usize::try_from(value).ok())
                .ok_or_else(|| "ai_compact requires a nonnegative budget_bytes".to_string())?;
            let system = a
                .get("system_bytes")
                .and_then(Value::as_u64)
                .and_then(|value| usize::try_from(value).ok())
                .unwrap_or(0);
            if budget > 480 * 1024 || system > 480 * 1024 {
                return Err("context budgets are limited to 480 KiB".into());
            }
            Ok(json!(crate::ai::compact_messages(
                &messages, budget, system
            )))
        })();
        self.ai_json_tool(id, result)
    }

    pub(super) fn ai_evaluate(&mut self, id: &str, a: &Value) -> Result<String, String> {
        self.tool_start(id, "Evaluate agent observations", "other", None);
        let result = (|| -> Result<Value, String> {
            let cases: Vec<crate::ai::EvalCase> = serde_json::from_value(
                a.get("cases")
                    .cloned()
                    .ok_or_else(|| "ai_evaluate requires cases".to_string())?,
            )
            .map_err(|e| format!("invalid evaluation cases: {e}"))?;
            let observations: Vec<crate::ai::EvalObservation> = serde_json::from_value(
                a.get("observations")
                    .cloned()
                    .ok_or_else(|| "ai_evaluate requires observations".to_string())?,
            )
            .map_err(|e| format!("invalid observations: {e}"))?;
            if observations.len() != cases.len() {
                return Err("evaluation cases and observations must have equal lengths".into());
            }
            let mut observations = observations.into_iter();
            let report = crate::ai::EvalHarness::run(&cases, |_| {
                observations
                    .next()
                    .unwrap_or_else(|| crate::ai::EvalObservation::new(false, false, 0, 0.0))
            })?;
            Ok(json!(report))
        })();
        self.ai_json_tool(id, result)
    }

    /// Verify that a caller-supplied evidence record refers to an actual
    /// workspace line. The returned excerpt is read from disk, not copied from
    /// the model's claim, and the path is normalized back to a workspace-relative
    /// path before entering the cognition engine.
    pub(super) fn verify_cognition_evidence(&self, value: &Value) -> Result<Vec<crate::ai::Evidence>, String> {
        let supplied: Vec<crate::ai::Evidence> = if value.is_null() {
            Vec::new()
        } else {
            serde_json::from_value(value.clone())
                .map_err(|error| format!("invalid cognition evidence: {error}"))?
        };
        if supplied.len() > 64 {
            return Err("ai_cognition evidence is limited to 64 records".into());
        }
        let mut verified = Vec::with_capacity(supplied.len());
        let mut excerpt_bytes = 0usize;
        for candidate in supplied {
            let path = self.resolve(&candidate.path)?;
            self.runtime
                .authorize("ai_cognition", Some(&path), &self.cwd)?;
            let metadata = std::fs::metadata(&path).map_err(|error| {
                format!("cannot read cognition evidence {}: {error}", candidate.path)
            })?;
            if !metadata.is_file() || metadata.len() > 2 * 1024 * 1024 {
                return Err("cognition evidence must be a text file no larger than 2 MiB".into());
            }
            let (_, text) = read_text(&path)?;
            let line_index = candidate
                .line
                .checked_sub(1)
                .ok_or_else(|| "cognition evidence line must be positive".to_string())?;
            let line = text.lines().nth(line_index).ok_or_else(|| {
                format!("cognition evidence line {} does not exist", candidate.line)
            })?;
            let excerpt = candidate.excerpt.trim();
            if excerpt.is_empty() || !line.contains(excerpt) {
                return Err(format!(
                    "cognition evidence excerpt does not occur on {}:{}",
                    candidate.path, candidate.line
                ));
            }
            if line.len() > 8192 {
                return Err("cognition evidence line exceeds 8192 bytes".into());
            }
            excerpt_bytes = excerpt_bytes.saturating_add(line.len());
            if excerpt_bytes > 256 * 1024 {
                return Err("cognition evidence excerpts exceed 256 KiB".into());
            }
            verified.push(crate::ai::Evidence {
                id: candidate.id,
                path: self.rel(&path),
                line: candidate.line,
                excerpt: line.to_string(),
            });
        }
        Ok(verified)
    }

    /// Execute one model-backed cognition operation through the same provider
    /// and credential policy as the ordinary agent turn. The inner request has
    /// no tools and is non-streaming, so it cannot recurse into this tool.
    pub(super) fn ai_cognition(&mut self, id: &str, a: &Value) -> Result<String, String> {
        self.tool_start(id, "Model-backed AI cognition", "other", None);
        let result = (|| -> Result<Value, String> {
            let operation_id = a
                .get("operation")
                .and_then(Value::as_str)
                .ok_or_else(|| "ai_cognition requires an operation id".to_string())?;
            let operation = crate::ai::CognitionOperation::from_id(operation_id)
                .ok_or_else(|| "unknown cognition operation".to_string())?;
            let mut input = a
                .get("input")
                .cloned()
                .ok_or_else(|| "ai_cognition requires an input object".to_string())?;
            if !input.is_object() {
                return Err("ai_cognition input must be a JSON object".into());
            }
            // Evidence in the operation payload is ignored. Only the separate
            // evidence argument is eligible for host verification below.
            if let Some(object) = input.as_object_mut() {
                object.remove("evidence");
            }
            let supplied_evidence = a.get("evidence").unwrap_or(&Value::Null);
            if operation == crate::ai::CognitionOperation::SemanticPiiDetection
                && !supplied_evidence.is_null()
                && !supplied_evidence
                    .as_array()
                    .is_some_and(|items| items.is_empty())
            {
                // Reject malformed evidence before deserialization can echo a
                // caller-supplied value in an error for this sensitive operation.
                return Err("CX-15 does not accept evidence records".into());
            }
            let evidence = self.verify_cognition_evidence(supplied_evidence)?;
            if operation == crate::ai::CognitionOperation::SemanticPiiDetection
                && !evidence.is_empty()
            {
                return Err("CX-15 does not accept evidence records".into());
            }
            input["evidence"] = serde_json::to_value(evidence)
                .map_err(|error| format!("cannot encode cognition evidence: {error}"))?;

            let endpoint = match &self.local {
                Some(local) => local.endpoint.clone(),
                None => crate::provider::endpoint(&self.options),
            };
            if operation == crate::ai::CognitionOperation::SemanticPiiDetection
                && !is_loopback_cognition_endpoint(&endpoint)
            {
                return Err(
                    "CX-15 requires loopback-only inference to protect personal data".into(),
                );
            }
            if self.model.is_empty() && !self.options.uses_local() && self.local.is_none() {
                self.models =
                    custom_models(&self.http, &self.options).map_err(|step| match step {
                        Step::Cancelled => "cognition model discovery was cancelled".to_string(),
                        Step::Failed(message, _) => message,
                    })?;
                self.model = self.models[0].0.clone();
            }
            let model = match &self.local {
                Some(local) => local.model.clone(),
                None => self.model.clone(),
            };
            // A local fallback never receives a custom provider's key, even
            // when the original configuration is custom.
            let key = if self.local.is_some() {
                None
            } else {
                crate::provider::authorization(&self.options, &endpoint)?
            };
            let transport = crate::ai::HttpCognitionModel::new(&self.http, endpoint, model, key)
                .with_timeout(self.call_timeout());
            let engine = crate::ai::CognitionEngine::new(transport);
            let response = engine.execute(operation, input)?;
            serde_json::to_value(response)
                .map_err(|error| format!("cannot encode cognition response: {error}"))
        })();
        self.ai_json_tool(id, result)
    }

    /// Model-callable transactional patch tool.  Preview is the default;
    /// applying obtains every write verdict before the first disk write.
    pub(super) fn ai_patch(&mut self, id: &str, a: &Value) -> Result<String, String> {
        let dry_run = a.get("dry_run").and_then(Value::as_bool).unwrap_or(true);
        let patches: Vec<crate::ai::FilePatch> = a
            .get("patches")
            .cloned()
            .ok_or_else(|| "ai_patch requires a patches array".to_string())
            .and_then(|value| {
                serde_json::from_value(value).map_err(|e| format!("invalid ai_patch patches: {e}"))
            })?;
        self.tool_start(id, "AI patch transaction", "edit", None);
        let result = (|| -> Result<crate::ai::PatchPreview, String> {
            // Resolve and authorize every nested patch path before any I/O.
            // The generic tool wrapper only sees a top-level `path`, so it
            // cannot enforce capability roots for this tool's patch array.
            for patch in &patches {
                let path = self.resolve(&patch.path)?;
                self.runtime.authorize("ai_patch", Some(&path), &self.cwd)?;
            }
            // Validate the complete transaction before asking for any write
            // approval. The apply path below repeats this check against disk
            // to close the time-of-check/time-of-use gap.
            let preview = crate::ai::PatchTransaction::preview_disk(&self.cwd, &patches)?;
            if dry_run {
                return Ok(preview);
            }
            for patch in &patches {
                let path = self.resolve(&patch.path)?;
                let rel = self.rel(&path);
                // Govern the complete transaction before applying any
                // patch. A rejected later file cannot leave earlier writes.
                self.govern_write(id, &rel, if patch.create { "create" } else { "edit" })?;
            }
            crate::ai::PatchTransaction::apply_disk(&self.cwd, &patches)
        })();
        match result {
            Ok(preview) => {
                let output = json!({
                    "dry_run": dry_run,
                    "changed": preview.changed.clone(),
                    "planned_files": preview.updated.len(),
                });
                self.tool_end(id, true, vec![Self::text_block(&output.to_string())]);
                Ok(output.to_string())
            }
            Err(error) => Err(error),
        }
    }

    // ---------- Ultra-useful AI methods ----------
    // Each method: deterministic context gathering -> one model call
    // (honest unavailable state, never invented output) ->
    // deterministic verification -> preview by default, apply only
    // through govern_write. See core::ai_spine::MethodKind.

    pub(super) fn method_model(
        &mut self,
        method: MethodKind,
        pack: &ContextPack,
    ) -> Result<(String, crate::core::ai_spine::ParsedOutput), String> {
        if self.options.uses_local() && self.local.is_none() {
            return Err(
                "local model is not running (start it with local_inference action=start)".into(),
            );
        }
        let endpoint = match &self.local {
            Some(local) => local.endpoint.clone(),
            None => crate::provider::endpoint(&self.options),
        };
        if endpoint.trim().is_empty() {
            return Err("no model endpoint configured".into());
        }
        if self.model.is_empty() && self.local.is_none() {
            self.models = custom_models(&self.http, &self.options).map_err(|step| match step {
                Step::Cancelled => "model discovery was cancelled".to_string(),
                Step::Failed(message, _) => message,
            })?;
            self.model = self.models[0].0.clone();
        }
        let model = match &self.local {
            Some(local) => local.model.clone(),
            None => self.model.clone(),
        };
        if model.trim().is_empty() {
            return Err("no model configured".into());
        }
        let key = if self.local.is_some() {
            None
        } else {
            crate::provider::authorization(&self.options, &endpoint)?
        };
        let prompt = compose_method_prompt(method, pack);
        let body = json!({
            "model": model,
            "messages": [{"role": "user", "content": prompt}],
            "max_tokens": self.options.max_output_tokens.min(4096),
            "stream": false
        });
        let mut request = self
            .http
            .post(format!(
                "{}/chat/completions",
                endpoint.trim_end_matches('/')
            ))
            .config()
            .timeout_per_call(Some(self.call_timeout()))
            .max_redirects(0)
            .build()
            .header("Content-Type", "application/json");
        if let Some(key) = &key {
            request = request.header("Authorization", format!("Bearer {}", key.expose()));
        }
        let response = request
            .send(body.to_string())
            .map_err(|e| crate::provider::sanitize(&e.to_string(), key.as_ref()))?;
        let status = response.status().as_u16();
        let mut bytes = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(2 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| crate::provider::sanitize(&e.to_string(), key.as_ref()))?;
        if status != 200 {
            let message = serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|v| {
                    v.pointer("/error/message")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_else(|| format!("HTTP {status}"));
            return Err(crate::provider::sanitize(&message, key.as_ref()));
        }
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|_| "model returned invalid JSON".to_string())?;
        if let Some(used) = value.pointer("/usage/total_tokens").and_then(Value::as_u64)
            && let Some(turn) = &mut self.turn_research
        {
            turn.tokens += used;
        }
        let content = value
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if content.trim().is_empty() {
            return Err("model returned an empty reply".into());
        }
        let parsed = parse_method_output(method, &content);
        Ok((content, parsed))
    }

    pub(super) fn workspace_files_capped(&self, limit: usize) -> Vec<PathBuf> {
        let mut files = Vec::new();
        for entry in ignore::WalkBuilder::new(&self.cwd)
            .hidden(false)
            .build()
            .flatten()
        {
            if entry.file_name() == ".git"
                || !entry.file_type().is_some_and(|t| t.is_file())
                || crate::credentials::is_private_path(entry.path())
            {
                continue;
            }
            files.push(entry.path().to_path_buf());
            if files.len() >= limit {
                break;
            }
        }
        files
    }

    pub(super) fn toolchain(&self) -> &'static str {
        let names: Vec<String> = std::fs::read_dir(&self.cwd)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        toolchain_hint(names.iter().map(String::as_str))
    }

    pub(super) fn line_window(text: &str, line: usize, radius: usize) -> String {
        let start = line.saturating_sub(radius).max(1);
        text.lines()
            .enumerate()
            .skip(start - 1)
            .take(radius * 2 + 1)
            .map(|(i, l)| format!("{}: {l}", i + 1))
            .collect::<Vec<_>>()
            .join("\n")
    }
}
