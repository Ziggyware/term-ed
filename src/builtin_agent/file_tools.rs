use super::*;

impl Worker {
    pub(super) fn list_files(&self, id: &str, path: &str, extension: &str) -> Result<String, String> {
        let dir = self.resolve_read(if path.is_empty() { "." } else { path })?;
        self.tool_start(
            id,
            &format!("List {}", if path.is_empty() { "." } else { path }),
            "read",
            None,
        );
        let mut files = Vec::new();
        for e in ignore::WalkBuilder::new(&dir)
            .hidden(false)
            .build()
            .flatten()
        {
            let ext_ok = extension.is_empty()
                || e.path().extension().and_then(|x| x.to_str()) == Some(extension);
            if e.file_name() == ".git"
                || !e.file_type().is_some_and(|t| t.is_file())
                || crate::credentials::is_private_path(e.path())
                || !ext_ok
            {
                continue;
            }
            files.push(self.rel(e.path()));
            if files.len() >= 400 {
                files.push("… (truncated)".into());
                break;
            }
        }
        files.sort();
        let out = files.join("\n");
        self.tool_end(
            id,
            true,
            vec![Self::text_block(&format!("{} files", files.len()))],
        );
        Ok(if out.is_empty() {
            "(no files)".into()
        } else {
            out
        })
    }

    pub(super) fn read_file(&self, id: &str, path: &str, a: &Value) -> Result<String, String> {
        let p = self.resolve_read(path)?;
        self.tool_start(id, &format!("Read {}", self.rel(&p)), "read", Some(&p));
        let meta = std::fs::metadata(&p).map_err(|e| format!("cannot read {path}: {e}"))?;
        if meta.is_dir() {
            return Err(format!("{path} is a directory; use list_files"));
        }
        if meta.len() > 2 * 1024 * 1024 {
            return Err(
                "Text tool read exceeds 2 MiB; use a smaller file or editor excerpt".into(),
            );
        }
        let (_, text) = read_text(&p)?;
        if a.get("outline").and_then(Value::as_bool).unwrap_or(false) {
            let out = outline_lines(&text);
            self.tool_end(id, true, vec![]);
            return Ok(out);
        }
        let start = a
            .get("start_line")
            .and_then(Value::as_u64)
            .map(|n| n.max(1) as usize);
        let end = a
            .get("end_line")
            .and_then(Value::as_u64)
            .map(|n| n as usize);
        // Collect the requested window (the file is at most 2 MiB),
        // then elide head+tail if it exceeds the 60k budget: the end
        // of a file (exports, main, tests) matters as often as the
        // start, and a head-only cut silently discards it.
        let start_idx = start.unwrap_or(1).saturating_sub(1);
        let take = end
            .map(|e| e.saturating_sub(start_idx))
            .unwrap_or(usize::MAX);
        let mut body = String::with_capacity(text.len().min(60_000));
        let mut first = true;
        for line in text.lines().skip(start_idx).take(take) {
            if !first {
                body.push('\n');
            }
            first = false;
            body.push_str(line);
            if body.len() > 60_000 {
                break;
            }
        }
        if body.len() > 60_000 {
            body = crate::ai::elide_middle(&body, 60_000);
            body.push_str(
                "\n(read_file with outline:true lists symbols; start_line/end_line select a window)",
            );
        }
        self.tool_end(id, true, vec![]);
        Ok(body)
    }

    /// Batch read: several files in one tool call under one shared
    /// character budget, so planning over related files costs one
    /// round-trip instead of one per file. Per-file errors are
    /// reported inline and never fail the batch.
    pub(super) fn read_files(&self, id: &str, a: &Value) -> Result<String, String> {
        let paths: Vec<String> = a
            .get("paths")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .take(8)
                    .collect()
            })
            .unwrap_or_default();
        if paths.is_empty() {
            return Err("read_files requires a non-empty paths array".into());
        }
        self.tool_start(id, &format!("Read {} files", paths.len()), "read", None);
        let start = a
            .get("start_line")
            .and_then(Value::as_u64)
            .map(|n| n.max(1) as usize);
        let end = a
            .get("end_line")
            .and_then(Value::as_u64)
            .map(|n| n as usize);
        let mut budget = 60_000usize;
        let mut sections: Vec<String> = Vec::new();
        let mut ok = 0usize;
        for path in &paths {
            let (section, is_error) = match self.resolve_read(path).and_then(|p| {
                let meta = std::fs::metadata(&p).map_err(|e| format!("cannot read {path}: {e}"))?;
                if meta.is_dir() {
                    return Err(format!("{path} is a directory; use list_files"));
                }
                if meta.len() > 2 * 1024 * 1024 {
                    return Err(format!(
                        "{path} exceeds 2 MiB; use read_file with a line range"
                    ));
                }
                let (_, text) = read_text(&p)?;
                let skip = start.unwrap_or(1).saturating_sub(1);
                let take = end.map(|e| e.saturating_sub(skip)).unwrap_or(usize::MAX);
                let body: String = text
                    .lines()
                    .skip(skip)
                    .take(take)
                    .collect::<Vec<_>>()
                    .join("\n");
                Ok(format!("=== {} ===\n{body}", self.rel(&p)))
            }) {
                Ok(s) => {
                    ok += 1;
                    (s, false)
                }
                Err(e) => (format!("=== {path} ===\n[error: {e}]"), true),
            };
            if is_error {
                sections.push(section);
            } else if section.len() > budget {
                if budget >= 256 {
                    sections.push(crate::ai::elide_middle(&section, budget));
                    budget = 0;
                } else {
                    sections.push(format!(
                        "=== {path} ===\n[skipped: shared 60k read budget exhausted; use read_file with a line range]"
                    ));
                }
            } else {
                budget -= section.len();
                sections.push(section);
            }
        }
        self.tool_end(
            id,
            true,
            vec![Self::text_block(&format!(
                "{ok} of {} files read",
                paths.len()
            ))],
        );
        Ok(sections.join("\n\n"))
    }

    pub(super) fn search(
        &self,
        id: &str,
        pattern: &str,
        path: &str,
        count_only: bool,
    ) -> Result<String, String> {
        // Literal fast path: a pattern with no regex metacharacters is
        // a plain substring search — no regex compilation, cheaper scans.
        let literal = !pattern.chars().any(|c| {
            matches!(
                c,
                '\\' | '.' | '^' | '$' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
            )
        });
        let re = if literal {
            None
        } else {
            Some(regex::Regex::new(pattern).map_err(|e| format!("bad pattern: {e}"))?)
        };
        let hit = |line: &str| match &re {
            Some(re) => re.is_match(line),
            None => line.contains(pattern),
        };
        let dir = self.resolve_read(if path.is_empty() { "." } else { path })?;
        self.tool_start(id, &format!("Search \"{pattern}\""), "search", None);
        let mut hits = Vec::new();
        let mut counts: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        'files: for e in ignore::WalkBuilder::new(&dir).build().flatten() {
            if !e.file_type().is_some_and(|t| t.is_file())
                || crate::credentials::is_private_path(e.path())
            {
                continue;
            }
            if std::fs::metadata(e.path()).is_ok_and(|m| m.len() > 2 * 1024 * 1024) {
                continue;
            }
            let Ok((_, text)) = read_text(e.path()) else {
                continue;
            };
            let rel = self.rel(e.path());
            for (n, line) in text.lines().enumerate() {
                if hit(line) {
                    if count_only {
                        *counts.entry(rel.clone()).or_insert(0) += 1;
                    } else {
                        let l: String = line.trim().chars().take(200).collect();
                        hits.push(format!("{}:{}: {l}", rel, n + 1));
                        if hits.len() >= 100 {
                            break 'files;
                        }
                    }
                }
            }
            if count_only && counts.len() >= 200 {
                break;
            }
        }
        if count_only {
            let mut rows: Vec<(usize, String)> = counts.into_iter().map(|(p, c)| (c, p)).collect();
            rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            let total: usize = rows.iter().map(|(c, _)| *c).sum();
            let files = rows.len();
            self.tool_end(
                id,
                true,
                vec![Self::text_block(&format!(
                    "{total} matches in {files} files"
                ))],
            );
            if rows.is_empty() {
                return Ok("No matches.".into());
            }
            return Ok(rows
                .into_iter()
                .map(|(c, p)| format!("{p}: {c}"))
                .collect::<Vec<_>>()
                .join("\n"));
        }
        self.tool_end(
            id,
            true,
            vec![Self::text_block(&format!("{} matches", hits.len()))],
        );
        Ok(if hits.is_empty() {
            "No matches.".into()
        } else {
            hits.join("\n")
        })
    }

    /// Issue a governed write order for `rel` on behalf of this worker.
    ///
    /// Every agent file write — the main agent's or a sub-agent's — goes
    /// through here before it touches disk. The order takes the next global
    /// sequence number (sub-agents run concurrently on separate workers, so
    /// the sequence is process-wide: the number an order is granted is the
    /// order writes are issued in). The permission policy risk-scores the
    /// target: ordinary files auto-allow, build/CI configuration is put to
    /// the user, and secrets or VCS internals are blocked outright. The
    /// order and its verdict are emitted on the AG-UI stream, so every
    /// write is attributable and auditable.
    pub(super) fn govern_write(&mut self, tool_id: &str, rel: &str, kind: &str) -> Result<u64, String> {
        if self.options.read_only {
            return Err("Agent is read-only".into());
        }
        let seq = WRITE_ORDER_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
        let verdict = self
            .policy
            .evaluate_write(rel, kind, &self.cwd.to_string_lossy());
        let verdict_json = match &verdict {
            PermissionVerdict::AutoAllow { score, rationale } => {
                json!({"type": "AutoAllow", "score": score, "rationale": rationale})
            }
            PermissionVerdict::PromptUser { score, rationale } => {
                json!({"type": "PromptUser", "score": score, "rationale": rationale})
            }
            PermissionVerdict::Block { score, reason } => {
                json!({"type": "Block", "score": score, "reason": reason})
            }
        };
        self.agui.emit(
            "write:ordered",
            "builtin",
            json!({
                "seq": seq,
                "path": rel,
                "kind": kind,
                "verdict": verdict_json.clone(),
            }),
        );
        self.agui.emit(
            "decision:evaluated",
            "builtin",
            json!({
                "metric": "file_write_risk",
                "path": rel,
                "kind": kind,
                "backend": self.decisions.backend_name(),
                "verdict": verdict_json,
            }),
        );
        match verdict {
            PermissionVerdict::AutoAllow { .. } => Ok(seq),
            PermissionVerdict::Block { score, reason } => Err(format!(
                "Write order #{seq} blocked by policy (risk {score:.2}): {reason}"
            )),
            PermissionVerdict::PromptUser { score, rationale } => {
                let desc =
                    format!("write order #{seq}: {kind} {rel} (risk {score:.2}: {rationale})");
                if self.permission(tool_id, &desc) {
                    Ok(seq)
                } else {
                    Err(format!(
                        "The user rejected write order #{seq} ({kind} {rel})."
                    ))
                }
            }
        }
    }
}
