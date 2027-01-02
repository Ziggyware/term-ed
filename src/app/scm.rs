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

    // ---- Round 41: decipher git-flow hooks (timeline, scrubber,
    // parallel universes, bisect-by-concept, live drift alarm) ----

    pub(in crate::app) fn decipher_git(
        &self,
        args: &[&str],
    ) -> Result<String, String> {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&self.explorer.root)
            .args(args)
            .output()
            .map_err(|e| format!("git: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "git {}: {}",
                args.first().copied().unwrap_or_default(),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Full history + cluster touches for the current file: one
    /// `git show` snapshot per commit (capped), touches derived from
    /// the snapshot at the cursor's relative position. This is the
    /// live input ask-the-timeline was missing.
    pub(in crate::app) fn decipher_history(
        &self,
        cap: usize,
    ) -> (Vec<crate::core::timeline_lineage::HistoryCommit>, Vec<crate::core::timeline_lineage::ClusterTouch>) {
        use crate::core::ai_decipher_views_r41::touch_from_snapshot;
        let Some(rel) = self.rel_current_file() else {
            return (Vec::new(), Vec::new());
        };
        let count = cap.clamp(1, 120).to_string();
        let log = self
            .decipher_git(&[
                "log",
                "-n",
                &count,
                "--format=%H%x00%P%x00%ct%x00%s",
                "--",
                &rel,
            ])
            .unwrap_or_default();
        let commits = crate::core::timeline_lineage::parse_git_log(&log);
        let (cursor_line, total_lines) = self
            .editor()
            .map(|e| (e.cursor().0, e.doc.len_lines().max(1)))
            .unwrap_or((0, 1));
        let fraction = cursor_line as f32 / total_lines as f32;
        let mut snapshots: Vec<String> = Vec::new();
        for commit in &commits {
            let spec = format!("{}:{}", commit.hash, rel);
            let snapshot = self
                .decipher_git(&["show", &spec])
                .map(|t| t.chars().take(400_000).collect())
                .unwrap_or_default();
            snapshots.push(snapshot);
        }
        let mut touches = Vec::new();
        for (i, commit) in commits.iter().enumerate() {
            // Lines changed vs the parent snapshot (next in log order).
            let changed = match snapshots.get(i + 1) {
                Some(parent) => {
                    let a: std::collections::HashSet<&str> =
                        snapshots[i].lines().collect();
                    let b: std::collections::HashSet<&str> = parent.lines().collect();
                    a.symmetric_difference(&b).count()
                }
                None => snapshots[i].lines().count(),
            };
            if let Some(touch) =
                touch_from_snapshot(&commit.hash, &snapshots[i], fraction, changed)
            {
                touches.push(touch);
            }
        }
        (commits, touches)
    }

    pub(in crate::app) fn ask_timeline_list(&mut self) {
        let (commits, touches) = self.decipher_history(60);
        let cursor_cluster = touches.first().map(|t| t.cluster).unwrap_or(0);
        self.open_ai_lines(
            "🕰 Ask the timeline",
            "full cluster lineage + concept eras from git history",
            crate::core::timeline_lineage::full_timeline_lines(
                &commits,
                &touches,
                cursor_cluster,
            ),
        );
    }

    pub(in crate::app) fn time_scrubber_list(&mut self) {
        let (commits, _) = self.decipher_history(60);
        let scrubber = crate::core::ai_decipher_views_r41::TimeScrubber::new(commits);
        self.open_ai_lines(
            "⏳ Time scrubber",
            "drag through meaning history; newest commit selected",
            scrubber.lines(),
        );
    }

    /// Parallel universes: ghost overlay of another branch's version
    /// of the current file against the live buffer.
    pub(in crate::app) fn parallel_universe_list(&mut self, branch: &str) {
        let Some(rel) = self.rel_current_file() else {
            self.toast("Open a saved file first", ToastKind::Info);
            return;
        };
        let spec = format!("{branch}:{rel}");
        match self.decipher_git(&["show", &spec]) {
            Ok(other) => {
                let (text, _, _) = self.decipher_buffer();
                let rows = crate::core::ai_decipher_views_r41::branch_ghost_overlay(
                    &text, &other, 8,
                );
                self.open_ai_lines(
                    "🌌 Parallel universe",
                    "ghost = other branch meaning, matched by embedding",
                    crate::core::ai_decipher_views_r41::branch_ghost_lines(&rows),
                );
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn bisect_state_path(&self) -> std::path::PathBuf {
        self.explorer.root.join(".termed/bisect-concept.txt")
    }

    /// Bisect-by-concept in the git flow: seed from file history,
    /// persist state under .termed/, check out the probe commit when
    /// the tree is clean (never over dirty work).
    pub(in crate::app) fn semantic_bisect_start(&mut self, concept: &str) {
        let (commits, _) = self.decipher_history(80);
        if commits.len() < 2 {
            self.toast(
                "Bisect needs at least two commits touching this file",
                ToastKind::Info,
            );
            return;
        }
        let mut hashes: Vec<String> = commits.iter().map(|c| c.hash.clone()).collect();
        hashes.reverse(); // oldest first
        let mut bisect =
            crate::core::ai_decipher_views_r41::ConceptBisect::new(concept, hashes);
        if let (Some(first), Some(last)) = (
            bisect.commits.first().cloned(),
            bisect.commits.last().cloned(),
        ) {
            bisect.mark(&first, crate::core::ai_decipher_views_r41::BisectMark::Good);
            bisect.mark(&last, crate::core::ai_decipher_views_r41::BisectMark::Bad);
        }
        let path = self.bisect_state_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&path, bisect.to_lines());
        self.semantic_bisect_show(&bisect);
    }

    pub(in crate::app) fn semantic_bisect_mark(&mut self, mark: &str) {
        use crate::core::ai_decipher_views_r41::{BisectMark, ConceptBisect};
        let path = self.bisect_state_path();
        let Some(mut bisect) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| ConceptBisect::from_lines(&t))
        else {
            self.toast("No concept bisect in progress — start one first", ToastKind::Info);
            return;
        };
        let Some(probe) = bisect.probe().map(str::to_string) else {
            self.semantic_bisect_show(&bisect);
            return;
        };
        let parsed = match mark {
            "good" => BisectMark::Good,
            "skip" => BisectMark::Skip,
            _ => BisectMark::Bad,
        };
        bisect.mark(&probe, parsed);
        let _ = std::fs::write(&path, bisect.to_lines());
        self.semantic_bisect_show(&bisect);
    }

    fn semantic_bisect_show(
        &mut self,
        bisect: &crate::core::ai_decipher_views_r41::ConceptBisect,
    ) {
        let mut lines = bisect.lines();
        if let Some(probe) = bisect.probe().map(str::to_string) {
            let clean = crate::core::scm::status(&self.explorer.root)
                .map(|s| s.entries.is_empty())
                .unwrap_or(false);
            if clean {
                match self.decipher_git(&["checkout", "--quiet", &probe]) {
                    Ok(_) => lines.push(format!(
                        "  checked out probe {} (detached) — mark it good/bad/skip",
                        probe.chars().take(12).collect::<String>()
                    )),
                    Err(e) => lines.push(format!("  probe checkout failed: {e}")),
                }
            } else {
                lines.push(
                    "  working tree dirty — probe not checked out; commit/stash first".into(),
                );
            }
        }
        self.open_ai_lines(
            "🔎 Bisect by concept",
            "semantic bisection over file history",
            lines,
        );
    }

    /// Live drift alarm: measured coupling vs .termed/architecture-
    /// intent.txt (allow/forbid concept edges), plus coupling delta
    /// against the previous snapshot stored under .termed/.
    pub(in crate::app) fn drift_alarm_live_list(&mut self) {
        use crate::core::ai_decipher_views_r41::{
            build_architecture_graph, coupling_delta, drift_alarm_live,
            parse_architecture_intent, ArchEdge, ArchNode, ArchitectureGraph,
        };
        let (text, _, _) = self.decipher_buffer();
        let graph = build_architecture_graph(&text);
        let intent_text = std::fs::read_to_string(
            self.explorer.root.join(".termed/architecture-intent.txt"),
        )
        .unwrap_or_default();
        let intent = parse_architecture_intent(&intent_text);
        let mut lines = drift_alarm_live(&graph, &intent, 0.55);
        if intent_text.trim().is_empty() {
            lines.push(
                "  no .termed/architecture-intent.txt yet — add `allow A -> B` / `forbid A -> B` concept edges to arm the alarm"
                    .into(),
            );
        }
        // Coupling delta vs previous snapshot (start-line keyed).
        let snap_path = self.explorer.root.join(".termed/coupling-snapshot.txt");
        let prev = std::fs::read_to_string(&snap_path).unwrap_or_default();
        let mut prev_graph = ArchitectureGraph::default();
        for line in prev.lines() {
            let mut f = line.split_whitespace();
            if let (Some(a), Some(b), Some(s)) = (f.next(), f.next(), f.next()) {
                if let (Ok(a), Ok(b), Ok(s)) =
                    (a.parse::<usize>(), b.parse::<usize>(), s.parse::<f32>())
                {
                    let node = |start_line: usize| ArchNode {
                        id: 0,
                        label: String::new(),
                        concept: String::new(),
                        start_line,
                        end_line: start_line,
                        importance: 0.0,
                        x: 0.0,
                        y: 0.0,
                        radius: 0.0,
                    };
                    let from = prev_graph.nodes.len();
                    prev_graph.nodes.push(node(a));
                    prev_graph.nodes.push(node(b));
                    prev_graph.edges.push(ArchEdge {
                        from,
                        to: from + 1,
                        strength: s,
                    });
                }
            }
        }
        if !prev_graph.edges.is_empty() {
            lines.push("Coupling delta since last drift check:".into());
            lines.extend(coupling_delta(&prev_graph, &graph).lines());
        }
        let snapshot: String = graph
            .edges
            .iter()
            .filter_map(|e| {
                Some(format!(
                    "{} {} {:.3}\n",
                    graph.nodes.get(e.from)?.start_line,
                    graph.nodes.get(e.to)?.start_line,
                    e.strength
                ))
            })
            .collect();
        if let Some(parent) = snap_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&snap_path, snapshot);
        self.open_ai_lines(
            "🚨 Architecture drift alarm (live)",
            "measured coupling vs intended architecture",
            lines,
        );
    }
}
