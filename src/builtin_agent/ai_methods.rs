use super::*;

impl Worker {
    fn balanced_delimiters(text: &str) -> bool {
        let mut depth = [0i32; 3];
        for ch in text.chars() {
            match ch {
                '{' => depth[0] += 1,
                '}' => depth[0] -= 1,
                '(' => depth[1] += 1,
                ')' => depth[1] -= 1,
                '[' => depth[2] += 1,
                ']' => depth[2] -= 1,
                _ => {}
            }
            if depth.iter().any(|d| *d < 0) {
                return false;
            }
        }
        depth.iter().all(|d| *d == 0)
    }

    fn fenced_blocks(text: &str) -> Vec<String> {
        let mut blocks = Vec::new();
        let mut rest = text;
        while let Some(start) = rest.find("```") {
            let after = &rest[start + 3..];
            let Some(nl) = after.find('\n') else { break };
            let body = &after[nl + 1..];
            let Some(end) = body.find("```") else { break };
            blocks.push(body[..end].trim_end_matches('\n').to_string());
            rest = &body[end + 3..];
        }
        blocks
    }

    /// Run the toolchain's build/test step as post-apply verification
    /// through the normal command-approval path. Records PatchProof
    /// evidence directly (nested call bypasses the run_tool observer).
    fn run_verification(&mut self, id: &str, method: MethodKind) -> Value {
        if self.options.read_only || self.options.commands == CommandPolicy::Deny {
            return json!({"ran": false, "reason": "commands unavailable in this agent mode"});
        }
        let hint = self.toolchain();
        let plan = VerificationPlan::new_for(method.spine_kind(), hint);
        let Some(step) = plan
            .steps
            .iter()
            .find(|s| s.name == "test" || s.name == "build")
            .filter(|s| !s.argv.is_empty())
        else {
            return json!({"ran": false, "reason": format!("no recognized toolchain (hint '{hint}'); run your build/test manually"), "plan": plan.summary()});
        };
        let command = step.command_line();
        let kind = if step.name == "test" {
            VerificationKind::RegressionTests
        } else {
            VerificationKind::StaticAnalysis
        };
        match self.run_command(&format!("{id}-verify"), &command) {
            Ok(out) => {
                let passed = out.starts_with("exit code 0");
                if let Some(turn) = &mut self.turn_research {
                    turn.proof.add_result(
                        kind,
                        passed,
                        format!("{command} -> {}", out.lines().next().unwrap_or("")),
                    );
                }
                json!({"ran": true, "command": command, "passed": passed,
                       "output_tail": out.chars().rev().take(2000).collect::<String>().chars().rev().collect::<String>()})
            }
            Err(e) => json!({"ran": false, "command": command, "reason": e}),
        }
    }

    fn method_json(parsed: &crate::core::ai_spine::ParsedOutput) -> Value {
        json!({
            "sections": parsed.sections.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json::Map<String, Value>>(),
            "verdict": parsed.verdict,
            "confidence": parsed.confidence,
            "missing_sections": parsed.missing_sections,
            "contract_complete": parsed.is_complete(),
        })
    }

    pub(super) fn ai_fix_diagnostic(&mut self, id: &str, a: &Value) -> Result<String, String> {
        self.tool_start(id, "Fix diagnostic", "edit", None);
        let result = self.ai_fix_diagnostic_inner(id, a);
        self.ai_json_tool(id, result)
    }

    fn ai_fix_diagnostic_inner(&mut self, id: &str, a: &Value) -> Result<Value, String> {
        let s = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let (path, message) = (s("path"), s("message"));
        let line = a.get("line").and_then(Value::as_u64).unwrap_or(0) as usize;
        if path.is_empty() || message.is_empty() || line == 0 {
            return Err("ai_fix_diagnostic requires path, line, and message".into());
        }
        let resolved = self.resolve(&path)?;
        let (_, text) = read_text(&resolved)?;
        let total_lines = text.lines().count();
        if line > total_lines {
            return Err(format!(
                "diagnostic line {line} is past end of {path} ({total_lines} lines); re-check the diagnostic"
            ));
        }
        let mut pack = ContextPack::with_config_budget(
            format!("Diagnostic at {path}:{line}"),
            MethodKind::FixDiagnostic.spine_kind(),
            &self.options.ai,
        );
        pack.add_section(
            "Diagnostic",
            format!("{path}:{line} {} {}: {message}", s("severity"), s("code")),
            "LSP/compiler diagnostic supplied by caller",
        );
        pack.add_section(
            "Source Window",
            Self::line_window(&text, line, 40),
            "workspace file",
        );
        pack.add_section("Symbols", outline_lines(&text), "workspace index (outline)");
        let plan =
            VerificationPlan::new_for(MethodKind::FixDiagnostic.spine_kind(), self.toolchain());
        let apply = a.get("apply").and_then(Value::as_bool).unwrap_or(false);
        let (raw, parsed) = match self.method_model(MethodKind::FixDiagnostic, &pack) {
            Ok(pair) => pair,
            Err(e) => {
                return Ok(json!({
                    "model": format!("unavailable: {e}"),
                    "diagnostic": {"path": path, "line": line, "message": message},
                    "context_sections": pack.section_labels(),
                    "source_window": Self::line_window(&text, line, 10),
                    "verification_plan": plan.summary(),
                    "applied": false,
                    "note": "deterministic context gathered; no patch invented without a model",
                }));
            }
        };
        let edit = extract_proposed_edit(&raw);
        let (validation, applicable) = match &edit {
            Some((old, _)) => {
                let count = text.matches(old.as_str()).count();
                (
                    format!("old_text matches {count} time(s) in {path}"),
                    count == 1,
                )
            }
            None => (
                "model proposed no extractable old_text/new_text edit".into(),
                false,
            ),
        };
        let mut out = json!({
            "model": "ok",
            "analysis": Self::method_json(&parsed),
            "proposed_edit": edit.as_ref().map(|(old, new)| json!({"path": path, "old_text": old, "new_text": new})),
            "deterministic_validation": validation,
            "applicable": applicable,
            "verification_plan": plan.summary(),
            "applied": false,
        });
        if apply {
            if self.options.read_only {
                return Err("Denied: this agent is read-only; preview only".into());
            }
            let Some((old, new)) = edit.filter(|_| applicable) else {
                out["apply_refused"] =
                    json!("edit missing or not uniquely applicable; preview only");
                return Ok(out);
            };
            let rel = self.rel(&resolved);
            self.govern_write(id, &rel, "edit")?;
            // Re-read to close the check/use gap, then write.
            let (encoding, current) = read_text(&resolved)?;
            if current.matches(old.as_str()).count() != 1 {
                return Err(format!(
                    "{rel} changed since validation; re-run ai_fix_diagnostic"
                ));
            }
            let updated = current.replacen(old.as_str(), &new, 1);
            std::fs::write(&resolved, crate::text_encoding::encode(encoding, &updated))
                .map_err(|e| e.to_string())?;
            out["applied"] = json!(true);
            out["recheck"] = json!({
                "old_text_gone": !updated.contains(old.as_str()),
                "diagnostic_line_now": updated.lines().nth(line - 1).unwrap_or(""),
            });
            if a.get("verify").and_then(Value::as_bool).unwrap_or(true) {
                out["verification"] = self.run_verification(id, MethodKind::FixDiagnostic);
            }
        }
        Ok(out)
    }

    pub(super) fn ai_root_cause(&mut self, id: &str, a: &Value) -> Result<String, String> {
        self.tool_start(id, "Root cause localization", "other", None);
        let result = self.ai_root_cause_inner(a);
        self.ai_json_tool(id, result)
    }

    fn ai_root_cause_inner(&mut self, a: &Value) -> Result<Value, String> {
        let trace = a.get("trace").and_then(Value::as_str).unwrap_or("");
        if trace.trim().is_empty() || trace.len() > 256 * 1024 {
            return Err("ai_root_cause requires a bounded trace".into());
        }
        let frames = parse_stack_frames(trace);
        if frames.is_empty() {
            return Err("no stack frames (path:line) found in trace".into());
        }
        let files = self.workspace_files_capped(2000);
        let mut evidence: Vec<Value> = Vec::new();
        let mut pack = ContextPack::with_config_budget(
            "Root cause localization",
            MethodKind::RootCause.spine_kind(),
            &self.options.ai,
        );
        pack.add_section(
            "Trace",
            trace
                .chars()
                .take(
                    crate::core::ai_spine::SpinePolicy::new(&self.options.ai)
                        .excerpt_chars(4),
                )
                .collect::<String>(),
            "caller-supplied stack trace",
        );
        for frame in frames.iter().take(16) {
            let normalized = frame.path.replace('\\', "/");
            let resolved = self
                .resolve(&normalized)
                .ok()
                .filter(|p| p.is_file())
                .or_else(|| {
                    files
                        .iter()
                        .find(|f| {
                            let rel = self.rel(f);
                            rel == normalized
                                || normalized.ends_with(&format!("/{rel}"))
                                || rel.ends_with(&normalized)
                        })
                        .cloned()
                });
            let Some(resolved) = resolved else {
                evidence.push(json!({"frame": frame.path, "line": frame.line,
                    "function": frame.function, "in_workspace": false}));
                continue;
            };
            if evidence
                .iter()
                .filter(|e| e["in_workspace"] == json!(true))
                .count()
                >= 8
            {
                continue;
            }
            let rel = self.rel(&resolved);
            let window = read_text(&resolved)
                .map(|(_, text)| Self::line_window(&text, frame.line, 12))
                .unwrap_or_default();
            pack.add_section(
                format!("Frame {rel}:{}", frame.line),
                format!("function: {}\n{window}", frame.function),
                "workspace file at frame",
            );
            evidence.push(json!({"frame": rel, "line": frame.line,
                "function": frame.function, "in_workspace": true}));
        }
        let throw_site = evidence
            .iter()
            .find(|e| e["in_workspace"] == json!(true))
            .cloned();
        match self.method_model(MethodKind::RootCause, &pack) {
            Ok((_, parsed)) => Ok(json!({
                "model": "ok",
                "frames": evidence,
                "throw_site_candidate": throw_site,
                "analysis": Self::method_json(&parsed),
            })),
            Err(e) => Ok(json!({
                "model": format!("unavailable: {e}"),
                "frames": evidence,
                "throw_site_candidate": throw_site,
                "note": "frames parsed and workspace evidence gathered; cause ranking needs a model",
            })),
        }
    }

    pub(super) fn ai_nl_search(&mut self, id: &str, a: &Value) -> Result<String, String> {
        self.tool_start(id, "Natural-language code search", "search", None);
        let result = self.ai_nl_search_inner(a);
        self.ai_json_tool(id, result)
    }

    fn ai_nl_search_inner(&mut self, a: &Value) -> Result<Value, String> {
        let query = a.get("query").and_then(Value::as_str).unwrap_or("").trim();
        if query.is_empty() || query.len() > 2000 {
            return Err("ai_nl_search requires a bounded query".into());
        }
        let limit = a
            .get("limit")
            .and_then(Value::as_u64)
            .map(|n| (n as usize).clamp(1, 50))
            .unwrap_or(10);
        let terms: Vec<String> = search_tokens(query)
            .into_iter()
            .filter(|t| t.len() >= 3)
            .collect();
        if terms.is_empty() {
            return Err("query has no searchable terms".into());
        }
        let mut candidates: Vec<(String, usize, String)> = Vec::new();
        for file in self.workspace_files_capped(1500) {
            if candidates.len() >= 600 {
                break;
            }
            if std::fs::metadata(&file).is_ok_and(|m| m.len() > 512 * 1024) {
                continue;
            }
            let Ok((_, text)) = read_text(&file) else {
                continue;
            };
            let rel = self.rel(&file);
            for (i, line) in text.lines().enumerate() {
                let tokens = search_tokens(line);
                if terms.iter().any(|t| tokens.contains(t)) {
                    candidates.push((rel.clone(), i + 1, line.to_string()));
                    if candidates.len() >= 600 {
                        break;
                    }
                }
            }
        }
        let ranked = rank_locations(query, &candidates, limit);
        // Deterministic verification: every returned location exists
        // on disk at the stated line with matching content.
        let locations: Vec<Value> = ranked
            .iter()
            .map(|loc| {
                let verified = self
                    .resolve(&loc.path)
                    .ok()
                    .and_then(|p| read_text(&p).ok())
                    .is_some_and(|(_, text)| {
                        text.lines().nth(loc.line - 1).is_some_and(|l| {
                            l.trim().starts_with(loc.text.trim_end_matches('…').trim())
                        })
                    });
                json!({"path": loc.path, "line": loc.line, "text": loc.text,
                       "score": (loc.score * 100.0).round() / 100.0,
                       "matched_terms": loc.matched_terms, "verified_on_disk": verified})
            })
            .collect();
        // Embedding retrieval only when the local server is already
        // running; never stall a search starting one implicitly.
        let (embeddings, snippets) = if self.local.is_some() && self.options.retrieval.agent_context
        {
            let found = crate::embeddings::context_snippets_cached(
                &mut self.retrieval_cache,
                &self.http,
                &self.options,
                &self.cwd,
                query,
                &|_| {},
            );
            (if found.is_empty() { "no hits" } else { "used" }, found)
        } else {
            (
                "unavailable (embedding server not running); lexical ranking only",
                Vec::new(),
            )
        };
        let mut out = json!({
            "query": query,
            "candidates_considered": candidates.len(),
            "locations": locations,
            "embeddings": embeddings,
        });
        if a.get("explain").and_then(Value::as_bool).unwrap_or(true) {
            let mut pack = ContextPack::with_config_budget(
                format!("Where is: {query}"),
                MethodKind::NlSearch.spine_kind(),
                &self.options.ai,
            );
            pack.add_section(
                "Ranked Locations",
                ranked
                    .iter()
                    .map(|l| format!("{}:{}: {}", l.path, l.line, l.text))
                    .collect::<Vec<_>>()
                    .join("\n"),
                "deterministic BM25-lite ranking, verified on disk",
            );
            if !snippets.is_empty() {
                pack.add_section(
                    "Retrieved Context",
                    snippets.join("\n\n"),
                    "embedding retrieval",
                );
            }
            match self.method_model(MethodKind::NlSearch, &pack) {
                Ok((_, parsed)) => {
                    out["model"] = json!("ok");
                    out["analysis"] = Self::method_json(&parsed);
                }
                Err(e) => {
                    out["model"] = json!(format!("unavailable: {e}"));
                }
            }
        }
        Ok(out)
    }

    pub(super) fn ai_test_gen(&mut self, id: &str, a: &Value) -> Result<String, String> {
        self.tool_start(id, "Generate tests", "edit", None);
        let result = self.ai_test_gen_inner(id, a);
        self.ai_json_tool(id, result)
    }

    fn ai_test_gen_inner(&mut self, id: &str, a: &Value) -> Result<Value, String> {
        let s = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let (path, symbol) = (s("path"), s("symbol"));
        if path.is_empty() {
            return Err("ai_test_gen requires path".into());
        }
        let resolved = self.resolve(&path)?;
        let (_, text) = read_text(&resolved)?;
        let language = resolved
            .extension()
            .and_then(|e| e.to_str())
            .map(|ext| match ext {
                "rs" => "rust",
                "py" => "python",
                "ts" | "tsx" => "typescript",
                "js" | "jsx" => "javascript",
                "go" => "go",
                other => other,
            })
            .unwrap_or("unknown")
            .to_string();
        let target = if !symbol.is_empty()
            && let Some((i, _)) = text.lines().enumerate().find(|(_, l)| l.contains(&symbol))
        {
            Self::line_window(&text, i + 1, 60)
        } else {
            format!(
                "{}\n{}",
                outline_lines(&text),
                text.lines().take(200).collect::<Vec<_>>().join("\n")
            )
        };
        // Existing test style: files with test in the path that mention
        // the symbol or file stem.
        let stem = resolved
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let needle = if symbol.is_empty() {
            stem.clone()
        } else {
            symbol.clone()
        };
        let mut style_samples: Vec<String> = Vec::new();
        for file in self.workspace_files_capped(1500) {
            let rel = self.rel(&file);
            if !rel.to_ascii_lowercase().contains("test") || rel == path {
                continue;
            }
            if let Ok((_, sample)) = read_text(&file)
                && sample.contains(&needle)
            {
                style_samples.push(format!(
                    "=== {rel} ===\n{}",
                    sample.lines().take(60).collect::<Vec<_>>().join("\n")
                ));
                if style_samples.len() >= 2 {
                    break;
                }
            }
        }
        let (mutations, properties) = test_strengthening_plan(&language);
        let mut pack = ContextPack::with_config_budget(
            format!("Tests for {path}"),
            MethodKind::TestGen.spine_kind(),
            &self.options.ai,
        );
        pack.add_section("Target Code", target, "workspace file");
        pack.add_list_section(
            "Existing Test Style",
            &style_samples,
            "workspace tests referencing the target",
        );
        pack.add_section(
            "Mutation Plan",
            mutations.join("\n"),
            "deterministic strengthening plan",
        );
        pack.add_section(
            "Property Plan",
            properties.join("\n"),
            "deterministic strengthening plan",
        );
        let plan = VerificationPlan::new_for(MethodKind::TestGen.spine_kind(), self.toolchain());
        let apply = a.get("apply").and_then(Value::as_bool).unwrap_or(false);
        let (raw, parsed) = match self.method_model(MethodKind::TestGen, &pack) {
            Ok(pair) => pair,
            Err(e) => {
                return Ok(json!({
                    "model": format!("unavailable: {e}"),
                    "target": path, "language": language,
                    "existing_test_style_found": !style_samples.is_empty(),
                    "mutation_plan": mutations, "property_plan": properties,
                    "verification_plan": plan.summary(), "applied": false,
                }));
            }
        };
        let tests_section = parsed.section("Tests").unwrap_or(&raw);
        let code = Self::fenced_blocks(tests_section)
            .into_iter()
            .max_by_key(|b| b.len())
            .unwrap_or_default();
        let asserts = ["assert", "#[test]", "def test", "it(", "test(", "expect("]
            .iter()
            .any(|k| code.contains(k));
        let checks = json!({
            "has_code_block": !code.trim().is_empty(),
            "asserts": asserts,
            "references_target": code.contains(&needle) || code.contains(&stem),
            "balanced_delimiters": Self::balanced_delimiters(&code),
        });
        let sound = checks["has_code_block"] == json!(true)
            && checks["asserts"] == json!(true)
            && checks["balanced_delimiters"] == json!(true);
        let mut out = json!({
            "model": "ok",
            "analysis": Self::method_json(&parsed),
            "generated_tests": code,
            "deterministic_checks": checks,
            "mutation_plan": mutations, "property_plan": properties,
            "verification_plan": plan.summary(), "applied": false,
        });
        if apply {
            if self.options.read_only {
                return Err("Denied: this agent is read-only; preview only".into());
            }
            let test_path = s("test_path");
            if test_path.is_empty() {
                return Err("ai_test_gen apply=true requires test_path".into());
            }
            if !sound {
                out["apply_refused"] =
                    json!("generated tests failed deterministic checks; preview only");
                return Ok(out);
            }
            let target_path = self.resolve(&test_path)?;
            let rel = self.rel(&target_path);
            let exists = target_path.is_file();
            self.govern_write(id, &rel, if exists { "append" } else { "create" })?;
            if let Some(dir) = target_path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            let existing = if exists {
                read_text(&target_path).map(|(_, t)| t).unwrap_or_default()
            } else {
                String::new()
            };
            let separator = if existing.is_empty() || existing.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            std::fs::write(&target_path, format!("{existing}{separator}{code}\n"))
                .map_err(|e| e.to_string())?;
            out["applied"] = json!(true);
            out["test_path"] = json!(rel);
            if a.get("verify").and_then(Value::as_bool).unwrap_or(true) {
                out["verification"] = self.run_verification(id, MethodKind::TestGen);
            }
        }
        Ok(out)
    }

    pub(super) fn ai_conflict_resolve(&mut self, id: &str, a: &Value) -> Result<String, String> {
        self.tool_start(id, "Resolve merge conflict", "edit", None);
        let result = self.ai_conflict_resolve_inner(id, a);
        self.ai_json_tool(id, result)
    }

    fn ai_conflict_resolve_inner(&mut self, id: &str, a: &Value) -> Result<Value, String> {
        let path = a.get("path").and_then(Value::as_str).unwrap_or("");
        if path.is_empty() {
            return Err("ai_conflict_resolve requires path".into());
        }
        let resolved = self.resolve(path)?;
        let (encoding, text) = read_text(&resolved)?;
        let hunks = parse_conflicts(&text);
        if hunks.is_empty() {
            return Err(format!("no git conflict markers in {path}"));
        }
        let mut resolutions: Vec<Option<String>> =
            hunks.iter().map(resolve_conflict_deterministic).collect();
        let unresolved: Vec<usize> = resolutions
            .iter()
            .enumerate()
            .filter(|(_, r)| r.is_none())
            .map(|(i, _)| i)
            .collect();
        let mut model_status = "not needed (all hunks deterministic)".to_string();
        let mut analysis = Value::Null;
        if !unresolved.is_empty() {
            let mut pack = ContextPack::with_config_budget(
                format!("Merge conflict in {path}"),
                MethodKind::ConflictResolve.spine_kind(),
                &self.options.ai,
            );
            for &i in &unresolved {
                let hunk = &hunks[i];
                pack.add_section(
                    format!("Conflict Hunk {}", i + 1),
                    format!(
                        "ours ({}):\n{}\nbase:\n{}\ntheirs ({}):\n{}\nReturn each hunk's resolution as its own fenced block in the Resolution section, in hunk order.",
                        hunk.ours_label,
                        hunk.ours,
                        hunk.base.as_deref().unwrap_or("(no base; two-way conflict)"),
                        hunk.theirs_label,
                        hunk.theirs
                    ),
                    "git conflict markers in workspace file",
                );
            }
            match self.method_model(MethodKind::ConflictResolve, &pack) {
                Ok((raw, parsed)) => {
                    model_status = "ok".into();
                    analysis = Self::method_json(&parsed);
                    let blocks = Self::fenced_blocks(parsed.section("Resolution").unwrap_or(&raw));
                    if blocks.len() == unresolved.len() {
                        for (&i, block) in unresolved.iter().zip(blocks) {
                            resolutions[i] = Some(format!("{block}\n"));
                        }
                    } else {
                        model_status = format!(
                            "model returned {} resolution block(s) for {} unresolved hunk(s); preview only",
                            blocks.len(),
                            unresolved.len()
                        );
                    }
                }
                Err(e) => model_status = format!("unavailable: {e}"),
            }
        }
        // Reconstruct the file with whatever resolutions exist.
        let complete = resolutions.iter().all(|r| r.is_some());
        let reconstructed = if complete {
            let mut out = String::new();
            let mut hunk_index = 0usize;
            let mut in_conflict = false;
            for line in text.lines() {
                if line.starts_with("<<<<<<<") {
                    in_conflict = true;
                    if let Some(Some(resolution)) = resolutions.get(hunk_index) {
                        out.push_str(resolution);
                    }
                    hunk_index += 1;
                } else if line.starts_with(">>>>>>>") {
                    in_conflict = false;
                } else if !in_conflict {
                    out.push_str(line);
                    out.push('\n');
                }
            }
            Some(out)
        } else {
            None
        };
        let verification = reconstructed.as_ref().map(|content| {
            json!({
                "no_markers": !content.contains("<<<<<<<") && !content.contains(">>>>>>>"),
                "balanced_delimiters": Self::balanced_delimiters(content),
            })
        });
        let sound = verification.as_ref().is_some_and(|v| {
            v["no_markers"] == json!(true) && v["balanced_delimiters"] == json!(true)
        });
        let mut out = json!({
            "path": path,
            "hunks": hunks.len(),
            "deterministic_hunks": hunks.len() - unresolved.len(),
            "model": model_status,
            "analysis": analysis,
            "complete": complete,
            "verification": verification,
            "resolved_preview": reconstructed.as_ref().map(|c| c.chars().take(crate::core::ai_spine::SpinePolicy::new(&self.options.ai).excerpt_chars(6)).collect::<String>()),
            "applied": false,
        });
        if a.get("apply").and_then(Value::as_bool).unwrap_or(false) {
            if self.options.read_only {
                return Err("Denied: this agent is read-only; preview only".into());
            }
            let Some(content) = reconstructed.filter(|_| sound) else {
                out["apply_refused"] =
                    json!("resolution incomplete or failed verification; preview only");
                return Ok(out);
            };
            let rel = self.rel(&resolved);
            self.govern_write(id, &rel, "edit")?;
            std::fs::write(&resolved, crate::text_encoding::encode(encoding, &content))
                .map_err(|e| e.to_string())?;
            out["applied"] = json!(true);
        }
        Ok(out)
    }

    pub(super) fn ai_migrate(&mut self, id: &str, a: &Value) -> Result<String, String> {
        self.tool_start(id, "Migration plan", "other", None);
        let result = self.ai_migrate_inner(a);
        self.ai_json_tool(id, result)
    }

    fn ai_migrate_inner(&mut self, a: &Value) -> Result<Value, String> {
        let goal = a.get("goal").and_then(Value::as_str).unwrap_or("").trim();
        if goal.is_empty() || goal.len() > 2000 {
            return Err("ai_migrate requires a bounded goal".into());
        }
        let pattern = a
            .get("pattern")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let terms: Vec<String> = if pattern.is_empty() {
            search_tokens(goal)
                .into_iter()
                .filter(|t| t.len() >= 4)
                .take(6)
                .collect()
        } else {
            vec![pattern.to_string()]
        };
        if terms.is_empty() {
            return Err("ai_migrate needs a pattern or searchable goal terms".into());
        }
        let mut per_file: Vec<(String, usize)> = Vec::new();
        let mut callers = 0usize;
        let mut covering_tests = 0usize;
        for file in self.workspace_files_capped(2000) {
            if std::fs::metadata(&file).is_ok_and(|m| m.len() > 512 * 1024) {
                continue;
            }
            let Ok((_, text)) = read_text(&file) else {
                continue;
            };
            let hits: usize = terms.iter().map(|t| text.matches(t.as_str()).count()).sum();
            if hits == 0 {
                continue;
            }
            let rel = self.rel(&file);
            if rel.to_ascii_lowercase().contains("test") {
                covering_tests += 1;
            } else {
                callers += hits;
            }
            per_file.push((rel, hits));
        }
        per_file.sort_by(|x, y| y.1.cmp(&x.1).then_with(|| x.0.cmp(&y.0)));
        let public_api = goal.to_ascii_lowercase().contains("public")
            || goal.to_ascii_lowercase().contains("api")
            || pattern.contains("pub ");
        let blast = BlastRadius::estimate(per_file.len(), callers, covering_tests, public_api);
        let implicated: Vec<String> = per_file
            .iter()
            .take(20)
            .map(|(path, hits)| format!("{path}: {hits} match(es)"))
            .collect();
        let mut pack = ContextPack::with_config_budget(
            format!("Migration: {goal}"),
            MethodKind::Migrate.spine_kind(),
            &self.options.ai,
        );
        pack.add_section(
            "Goal",
            format!("{goal}\nSearch terms: {}", terms.join(", ")),
            "caller",
        );
        pack.add_section(
            "Deterministic Blast Radius",
            format!("{}\n{}", blast.summary(), blast.notes.join("\n")),
            "workspace scan",
        );
        pack.add_list_section("Implicated Files", &implicated, "workspace scan");
        let mut out = json!({
            "goal": goal,
            "terms": terms,
            "blast_radius": {
                "files": blast.files, "callers": blast.callers,
                "covering_tests": blast.tests, "risk_score": blast.risk_score,
                "risk_band": blast.risk_band(), "notes": blast.notes,
            },
            "implicated_files": implicated,
            "applied": false,
            "note": "plan only; ai_migrate never edits",
        });
        match self.method_model(MethodKind::Migrate, &pack) {
            Ok((_, parsed)) => {
                out["model"] = json!("ok");
                out["analysis"] = Self::method_json(&parsed);
            }
            Err(e) => {
                out["model"] = json!(format!("unavailable: {e}"));
                out["deterministic_skeleton"] = json!([
                    "1. Add the new form alongside the old; verify build+tests",
                    "2. Migrate implicated files in risk order (fewest callers first), verifying after each",
                    "3. Migrate covering tests; run the full suite",
                    "4. Remove the old form only when the scan shows zero matches",
                ]);
            }
        }
        Ok(out)
    }
}
