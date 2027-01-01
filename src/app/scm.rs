//! App methods: scm (split from app.rs by cohesion).

use super::*;

impl App {
    /// UE-327: refresh the desktop SCM cache off the UI thread.
    pub fn refresh_scm_cache_async(&mut self) {
        if self.job_runner.running_count() >= self.job_runner.capacity() {
            return;
        }
        let root = self.explorer.root.clone();
        self.job_runner.submit("scm-refresh", move || {
            let st = crate::core::scm::status(&root)?;
            let mut out = st.branch.clone().unwrap_or_default();
            for e in &st.entries {
                out.push_str(&format!(
                    "\n{}\t{}\t{}\t{}",
                    e.path,
                    e.label(),
                    u8::from(e.staged()),
                    u8::from(e.conflicted())
                ));
            }
            Ok(out)
        });
    }

    /// UE-337: diff the last two recorded responses.
    pub(in crate::app) fn http_diff_last(&mut self) {
        let (Some(newer), Some(older)) = (
            self.http_history.get_from_newest(0).cloned(),
            self.http_history.get_from_newest(1).cloned(),
        ) else {
            self.toast(
                "Run two HTTP requests first, then diff them",
                ToastKind::Info,
            );
            return;
        };
        let diff = crate::core::http_env::diff_summary(&older, &newer);
        let mut rows = vec![(
            format!("🌐 {}", diff.status_line),
            format!("latency {:+}ms", diff.latency_delta_ms),
            String::new(),
        )];
        for line in diff.render().lines() {
            rows.push((line.to_string(), String::new(), String::new()));
        }
        self.open_list(ListKind::Info, rows);
    }

    pub(in crate::app) fn scm_simple(&mut self, ok_label: &str, f: impl FnOnce(&Path) -> Result<String, String>) {
        let root = self.explorer.root.clone();
        match f(&root) {
            Ok(out) => {
                let first = out.lines().next().unwrap_or("").trim();
                self.toast(
                    if first.is_empty() {
                        ok_label.to_string()
                    } else {
                        format!("{ok_label}: {first}")
                    },
                    ToastKind::Success,
                );
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    pub(in crate::app) fn scm_status_list(&mut self) {
        let root = self.explorer.root.clone();
        match crate::core::scm::status(&root) {
            Ok(st) => {
                self.scm_branch_cache = st.branch.clone();
                self.scm_rows_cache = st
                    .entries
                    .iter()
                    .map(|e| (e.path.clone(), e.label(), e.staged(), e.conflicted()))
                    .collect();
                let mut rows = vec![(
                    format!("⎇ {}", st.summary()),
                    "Enter on a file stages/unstages it".to_string(),
                    String::new(),
                )];
                for e in &st.entries {
                    rows.push((
                        format!("{}{} {}", e.index, e.worktree, e.path),
                        format!("{} — Enter toggles staging", e.label()),
                        e.path.clone(),
                    ));
                }
                if st.entries.is_empty() {
                    rows.push(("Working tree clean".into(), String::new(), String::new()));
                }
                self.open_list(ListKind::Scm, rows);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    pub(in crate::app) fn scm_stage_current(&mut self) {
        let Some(rel) = self.rel_current_file() else {
            self.toast("Open a saved file first", ToastKind::Info);
            return;
        };
        let root = self.explorer.root.clone();
        match crate::core::scm::stage(&root, std::slice::from_ref(&rel)) {
            Ok(()) => self.toast(format!("Staged {rel}"), ToastKind::Success),
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    pub(in crate::app) fn scm_diff_stat(&mut self) {
        let root = self.explorer.root.clone();
        let mut rows = Vec::new();
        for staged in [false, true] {
            match crate::core::scm::diff_stat(&root, staged) {
                Ok(text) => {
                    rows.push((
                        if staged {
                            "— staged diff —".into()
                        } else {
                            "— unstaged diff —".into()
                        },
                        String::new(),
                        String::new(),
                    ));
                    if text.trim().is_empty() {
                        rows.push(("(no changes)".into(), String::new(), String::new()));
                    }
                    for line in text.lines() {
                        rows.push((line.to_string(), String::new(), String::new()));
                    }
                }
                Err(e) => {
                    self.toast(e, ToastKind::Error);
                    return;
                }
            }
        }
        self.open_list(ListKind::Info, rows);
    }

    pub(in crate::app) fn scm_stash_list(&mut self) {
        let root = self.explorer.root.clone();
        match crate::core::scm::stash_list(&root) {
            Ok(list) => {
                let rows = if list.is_empty() {
                    vec![("No stashes".into(), String::new(), String::new())]
                } else {
                    list.into_iter()
                        .map(|l| (l, "Enter copies this line".into(), String::new()))
                        .collect()
                };
                self.open_list(ListKind::Stash, rows);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    pub(in crate::app) fn scm_blame_line(&mut self) {
        let Some(rel) = self.rel_current_file() else {
            self.toast("Open a saved file first", ToastKind::Info);
            return;
        };
        let line = self.editor().map(|e| e.cursor().0 + 1).unwrap_or(1);
        let root = self.explorer.root.clone();
        match crate::core::scm::blame_line(&root, &rel, line) {
            Ok(text) => {
                self.clipboard.set(text.clone(), false);
                self.toast(format!("{rel}:{line} — {text}"), ToastKind::Info);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    pub(in crate::app) fn scm_history(&mut self) {
        let root = self.explorer.root.clone();
        match crate::core::scm::log(&root, 100) {
            Ok(lines) => {
                let rows = lines
                    .into_iter()
                    .map(|l| {
                        let hash = l.split_whitespace().next().unwrap_or("").to_string();
                        (l, "Enter copies the hash".into(), hash)
                    })
                    .collect();
                self.open_list(ListKind::History, rows);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    pub(in crate::app) fn scm_branch_list(&mut self) {
        let root = self.explorer.root.clone();
        match crate::core::scm::branches(&root) {
            Ok(list) => {
                let rows = list
                    .into_iter()
                    .map(|(name, current)| {
                        (
                            if current {
                                format!("● {name}")
                            } else {
                                name.clone()
                            },
                            if current {
                                "current branch".into()
                            } else {
                                "Enter switches".into()
                            },
                            name,
                        )
                    })
                    .collect();
                self.open_list(ListKind::Branches, rows);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    pub(crate) fn scm_commit_with(&mut self, message: &str) {
        self.scm_simple("Committed", |root| crate::core::scm::commit(root, message));
    }

    pub(crate) fn scm_create_branch_named(&mut self, name: &str) {
        let root = self.explorer.root.clone();
        match crate::core::scm::create_branch(&root, name.trim())
            .and_then(|_| crate::core::scm::switch_branch(&root, name.trim()))
        {
            Ok(out) => self.toast(
                format!("On branch {} {out}", name.trim()),
                ToastKind::Success,
            ),
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    // ---- UE-285: diff hunks ----

    pub(in crate::app) fn scm_diff_hunks(&mut self) {
        let Some(rel) = self.rel_current_file() else {
            self.toast("Open a saved file first", ToastKind::Info);
            return;
        };
        let root = self.explorer.root.clone();
        let mut rows = Vec::new();
        for staged in [false, true] {
            if let Ok(fd) = crate::core::diff_hunks::file_diff(&root, &rel, staged) {
                for (i, h) in fd.hunks.iter().enumerate() {
                    rows.push((
                        format!(
                            "{} {} (+{} −{})",
                            if staged { "● staged" } else { "○ unstaged" },
                            h.label(),
                            h.added(),
                            h.removed()
                        ),
                        format!(
                            "Enter {} this hunk",
                            if staged { "unstages" } else { "stages" }
                        ),
                        format!("{}\t{}\t{}", if staged { 1 } else { 0 }, rel, i),
                    ));
                    for line in h.preview(6).lines() {
                        rows.push((format!("    {line}"), String::new(), String::new()));
                    }
                }
            }
        }
        if rows.is_empty() {
            self.toast(format!("No diff hunks for {rel}"), ToastKind::Info);
            return;
        }
        self.open_list(ListKind::Hunks, rows);
    }

    // ---- UE-286: merge conflicts ----

    pub(in crate::app) fn scm_conflicts(&mut self) {
        let root = self.explorer.root.clone();
        let mut files = crate::core::diff_hunks::conflicted_files(&root).unwrap_or_default();
        if files.is_empty()
            && let Some(rel) = self.rel_current_file()
        {
            files.push(rel);
        }
        let mut rows = Vec::new();
        for rel in &files {
            let Ok(text) = std::fs::read_to_string(root.join(rel)) else {
                continue;
            };
            for (i, c) in crate::core::diff_hunks::parse_conflicts(&text)
                .iter()
                .enumerate()
            {
                rows.push((
                    format!(
                        "⚔ {rel}:{} — {} vs {} ({} vs {} lines)",
                        c.start_line + 1,
                        c.ours_label,
                        c.theirs_label,
                        c.ours.len(),
                        c.theirs.len()
                    ),
                    "Enter chooses a resolution".into(),
                    format!("{rel}\t{i}"),
                ));
            }
        }
        if rows.is_empty() {
            self.toast("No merge conflicts found", ToastKind::Info);
            return;
        }
        self.open_list(ListKind::Conflicts, rows);
    }
}
