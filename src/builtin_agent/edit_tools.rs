use super::*;

impl Worker {
    pub(super) fn edit_file(&mut self, id: &str, path: &str, old: &str, new: &str) -> Result<String, String> {
        let p = self.resolve(path)?;
        let rel = self.rel(&p);
        self.govern_write(id, &rel, "edit")?;
        self.tool_start(id, &format!("Edit {rel}"), "edit", Some(&p));
        let (encoding, text) = read_text(&p)?;
        // Tolerate CRLF files when the model sends LF snippets.
        let crlf = text.contains("\r\n");
        let (old_n, new_n) = if crlf {
            (old.replace('\n', "\r\n"), new.replace('\n', "\r\n"))
        } else {
            (old.into(), new.into())
        };
        let count = if old_n.is_empty() {
            0
        } else {
            text.matches(old_n.as_str()).count()
        };
        let updated = if count == 1 {
            text.replacen(old_n.as_str(), &new_n, 1)
        } else if count == 0 {
            // Whitespace-tolerant fallback: models often reproduce
            // indentation imperfectly. Accept only a unique line
            // sequence equal modulo trailing whitespace; absent or
            // ambiguous still fails closed with the same guidance.
            match fuzzy_replace_once(&text, old, new, crlf) {
                Some(u) => u,
                None => {
                    return Err(format!(
                        "old_text matched 0 times in {rel}; it must match exactly once (copy it exactly from read_file and add more context)"
                    ));
                }
            }
        } else {
            return Err(format!(
                "old_text matched {count} times in {rel}; it must match exactly once (copy it exactly from read_file and add more context)"
            ));
        };
        std::fs::write(&p, crate::text_encoding::encode(encoding, &updated))
            .map_err(|e| e.to_string())?;

        // Structured AEP patch tracking & AG-UI emission
        let patch = AepPatch::from_replace(&rel, old, new);
        self.agui.emit(
            "patch:applied",
            "builtin",
            json!({
                "path": rel,
                "old_text": old,
                "new_text": new,
                "hunk_count": patch.hunks.len(),
                "protocol": "AEP"
            }),
        );

        // Jev-Judge post-edit verification (ask_noul)
        let judge_ctx = DecisionContext {
            task_id: format!("edit_judge_{id}"),
            working_dir: self.cwd.to_string_lossy().into_owned(),
            session_history_summary: String::new(),
            metadata: json!({ "path": rel, "lines": updated.lines().count() }),
        };
        if let Ok(res) = self.decisions.ask_noul(
            "Did the edit apply cleanly and keep document valid?",
            &judge_ctx,
        ) {
            self.agui.emit(
                "decision:evaluated",
                "builtin",
                json!({
                    "query": "jev-judge: verify edit",
                    "judgment": res.judgment,
                    "confidence": res.confidence,
                    "margin": res.margin,
                    "rationale": res.rationale,
                    "backend": self.decisions.backend_name()
                }),
            );
        }

        self.tool_end(
            id,
            true,
            vec![json!({"type":"diff","path":p.display().to_string(),"oldText":old,"newText":new})],
        );
        Ok(format!("Edited {rel}."))
    }

    pub(super) fn write_file(&mut self, id: &str, path: &str, content: &str) -> Result<String, String> {
        let p = self.resolve(path)?;
        let rel = self.rel(&p);
        self.govern_write(id, &rel, "write")?;
        crate::document::ensure_text_target(&p).map_err(|e| e.to_string())?;
        let existing = read_text(&p).ok();
        let old = existing.as_ref().map(|(_, text)| text.clone());
        let write_encoding = existing
            .as_ref()
            .map(|(encoding, _)| *encoding)
            .unwrap_or(crate::text_encoding::TextEncoding::Utf8);
        self.tool_start(
            id,
            &format!("{} {rel}", if old.is_some() { "Write" } else { "Create" }),
            "edit",
            Some(&p),
        );
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&p, crate::text_encoding::encode(write_encoding, content))
            .map_err(|e| e.to_string())?;
        self.tool_end(id, true, vec![json!({"type":"diff","path":p.display().to_string(),"oldText":old,"newText":content})]);
        Ok(format!("Wrote {rel} ({} lines).", content.lines().count()))
    }

    /// Append one chunk to an existing file — the second half of the
    /// chunked-write pattern (write_file creates chunk one, append_file
    /// adds the rest), so a large file never has to fit in a single reply.
    /// Governed like every other write.
    pub(super) fn append_file(&mut self, id: &str, path: &str, content: &str) -> Result<String, String> {
        let p = self.resolve(path)?;
        let rel = self.rel(&p);
        self.govern_write(id, &rel, "append")?;
        crate::document::ensure_text_target(&p).map_err(|e| e.to_string())?;
        let (encoding, text) = read_text(&p).map_err(|e| {
            if e.contains("No such file") || e.contains("cannot find") {
                format!("append_file needs an existing file; use write_file to create {rel}")
            } else {
                e
            }
        })?;
        self.tool_start(id, &format!("Append to {rel}"), "edit", Some(&p));
        let updated = format!("{text}{content}");
        std::fs::write(&p, crate::text_encoding::encode(encoding, &updated))
            .map_err(|e| e.to_string())?;
        self.tool_end(id, true, vec![json!({"type":"diff","path":p.display().to_string(),"oldText":text,"newText":updated})]);
        Ok(format!(
            "Appended {} lines to {rel}.",
            content.lines().count()
        ))
    }
}
