//! App methods: editing (split from app.rs by cohesion).

use super::*;

impl App {
    pub fn word_wrap(&self) -> bool {
        self.settings.word_wrap.unwrap_or(self.compact)
    }

    // ---- UE round 16 helpers (UE-301..UE-320) ----

    pub(in crate::app) fn transform_list(&mut self) {
        let rows = crate::core::transform::catalog()
            .into_iter()
            .map(|t| {
                (
                    format!("{}: {}", t.category, t.title),
                    format!("{:?}", t.kind),
                    t.id.to_string(),
                )
            })
            .collect();
        self.open_list(ListKind::Transform, rows);
    }

    pub(in crate::app) fn transform_apply(&mut self, id: &str) {
        let Some(info) = crate::core::transform::find(id) else {
            return;
        };
        use crate::core::transform::TransformKind;
        let selected = self.editor().map(|e| e.selected_text()).unwrap_or_default();
        match info.kind {
            TransformKind::Copy | TransformKind::Extract => {
                let text = if selected.is_empty() {
                    self.editor()
                        .map(|e| e.doc.rope.to_string())
                        .unwrap_or_default()
                } else {
                    selected
                };
                match crate::core::transform::apply(id, &text) {
                    Ok(out) if out.is_empty() => self.toast("Nothing extracted", ToastKind::Info),
                    Ok(out) => {
                        self.clipboard.set(out, false);
                        self.toast(format!("{} copied", info.title), ToastKind::Success);
                    }
                    Err(e) => self.toast(e, ToastKind::Error),
                }
            }
            TransformKind::Replace => {
                if info.category == "Lines" && selected.is_empty() {
                    let id_owned = id.to_string();
                    self.transform_selected_lines(info.title, move |lines| {
                        let joined = lines.join("\n");
                        crate::core::transform::apply(&id_owned, &joined)
                            .map(|out| out.lines().map(str::to_owned).collect())
                            .unwrap_or(lines)
                    });
                } else {
                    let id_owned = id.to_string();
                    self.transform_selection_text(info.title, move |text| {
                        crate::core::transform::apply(&id_owned, text)
                            .unwrap_or_else(|_| text.to_string())
                    });
                }
            }
        }
    }

    // ============================================================ code intel

    /// The identifier under (or just before) the caret, if there is one.
    pub(in crate::app) fn symbol_under_caret(&self) -> Option<crate::code_intel::Word> {
        let e = self.editor()?;
        let (line, col) = e.cursor();
        crate::code_intel::word_at(&e.doc.line_str(line), col)
    }

    /// UE-240: symbol crumb for breadcrumbs (desktop parity with the
    /// TUI's enclosing-scope hint).
    pub fn breadcrumb_symbol(&self) -> Option<String> {
        self.symbol_under_caret().map(|w| w.text)
    }

    pub(in crate::app) fn doc_lines(&self) -> Vec<String> {
        match self.editor() {
            Some(e) => (0..e.doc.len_lines()).map(|l| e.doc.line_str(l)).collect(),
            None => Vec::new(),
        }
    }


    /// UE-238 round 42: indent fold ranges merged with LSP
    /// foldingRange results for the active file (widest end wins).
    pub(in crate::app) fn merged_fold_ranges(
        &self,
        lines: &[String],
    ) -> Vec<(usize, usize)> {
        let indent = crate::core::folding::fold_ranges(lines);
        match self
            .editor()
            .and_then(|e| e.doc.path.as_ref())
            .and_then(|p| self.lsp.folding.get(p))
        {
            Some(lsp) if !lsp.is_empty() => {
                crate::core::folding::merge_fold_ranges(&indent, lsp)
            }
            _ => indent,
        }
    }

    pub(in crate::app) fn fold_state_mut(&mut self) -> Option<&mut crate::core::folding::FoldState> {
        let path = self.editor()?.doc.path.clone()?;
        if !self.folds.iter().any(|(p, _)| *p == path) {
            self.folds
                .push((path.clone(), crate::core::folding::FoldState::default()));
        }
        self.folds
            .iter_mut()
            .find(|(p, _)| *p == path)
            .map(|(_, f)| f)
    }

    /// UE-238: fold/unfold the region headed at (or enclosing) the caret.
    pub(in crate::app) fn toggle_fold(&mut self) {
        let lines = self.doc_lines();
        if lines.is_empty() {
            return;
        }
        let caret = self.editor().map(|e| e.cursor().0).unwrap_or(0);
        let ranges = self.merged_fold_ranges(&lines);
        let header = ranges
            .iter()
            .filter(|(h, end)| *h <= caret && caret <= *end)
            .max_by_key(|(h, _)| *h)
            .map(|(h, _)| *h);
        let Some(header) = header else {
            self.toast("No foldable region at the caret", ToastKind::Info);
            return;
        };
        if let Some(state) = self.fold_state_mut() {
            let folded = state.toggle(header);
            self.toast(if folded { "Folded" } else { "Unfolded" }, ToastKind::Info);
        }
    }

    pub(in crate::app) fn set_all_folds(&mut self, fold: bool) {
        let lines = self.doc_lines();
        let ranges = self.merged_fold_ranges(&lines);
        if let Some(state) = self.fold_state_mut() {
            if fold {
                state.fold_all(&ranges);
            } else {
                state.unfold_all();
            }
            self.toast(
                if fold {
                    "Folded all regions"
                } else {
                    "Unfolded all regions"
                },
                ToastKind::Info,
            );
        }
    }

    /// UE round 41 fold snap: cloned fold state + ranges so jump
    /// handlers can snap a landing line via `FoldState::snap_dir`
    /// without holding a borrow across the editor mutation.
    pub(in crate::app) fn fold_snap_context(
        &self,
    ) -> Option<(crate::core::folding::FoldState, Vec<(usize, usize)>)> {
        let path = self.editor().and_then(|e| e.doc.path.clone())?;
        let (_, state) = self.folds.iter().find(|(p, _)| *p == path)?;
        if state.is_empty() {
            return None;
        }
        let lines = self.doc_lines();
        Some((state.clone(), self.merged_fold_ranges(&lines)))
    }

    /// Lines hidden by folding in the active editor (UE-238), for both
    /// renderers (session visible_lines + TUI editor view).
    pub fn folded_hidden_lines(&self) -> std::collections::BTreeSet<usize> {
        let Some(path) = self.editor().and_then(|e| e.doc.path.clone()) else {
            return Default::default();
        };
        let Some((_, state)) = self.folds.iter().find(|(p, _)| *p == path) else {
            return Default::default();
        };
        if state.is_empty() {
            return Default::default();
        }
        let lines = self.doc_lines();
        let ranges = self.merged_fold_ranges(&lines);
        state.hidden_lines(&ranges)
    }

    /// UE-278: (folded headers, all foldable headers) for gutter chevrons.
    pub fn fold_gutter_marks(
        &self,
    ) -> (
        std::collections::BTreeSet<usize>,
        std::collections::BTreeSet<usize>,
    ) {
        let Some(e) = self.editor() else {
            return Default::default();
        };
        if e.doc.len_lines() > 20_000 {
            return Default::default();
        }
        let lines = self.doc_lines();
        let ranges = self.merged_fold_ranges(&lines);
        let foldable: std::collections::BTreeSet<usize> = ranges.iter().map(|r| r.0).collect();
        let folded = match e.doc.path.as_ref() {
            Some(path) => self
                .folds
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, state)| {
                    foldable
                        .iter()
                        .copied()
                        .filter(|h| state.is_folded(*h))
                        .collect()
                })
                .unwrap_or_default(),
            None => Default::default(),
        };
        (folded, foldable)
    }

    pub(crate) fn inspect_symbol_fallback(&mut self) {
        self.inspect_symbol();
    }

    /// Explain what the symbol under the caret is and where it is used.
    pub(in crate::app) fn inspect_symbol(&mut self) {
        let Some(e) = self.editor() else { return };
        let (line, col) = e.cursor();
        let Some(word) = crate::code_intel::word_at(&e.doc.line_str(line), col) else {
            self.toast("Put the cursor on a name first", ToastKind::Info);
            return;
        };
        let report = crate::code_intel::inspect(&e.doc.rope.to_string(), &word);
        let mut items = vec![format!(
            "{} `{}` — {} use(s), {} declaration(s)",
            word.kind.label().to_uppercase(),
            word.text,
            report.references,
            report.definitions
        )];
        let mut hints: Vec<String> = vec![format!("on line {}", line + 1)];
        for finding in &report.findings {
            items.push(finding.clone());
            hints.push(String::new());
        }
        self.palette = Some(Palette {
            mode: PaletteMode::Inspect,
            items,
            hints,
            filtered: (0..1)
                .map(|index| crate::fuzzy::Scored {
                    index,
                    score: 0,
                    positions: Vec::new(),
                })
                .collect(),
            ..Palette::default()
        });
        self.focus = Focus::Palette;
    }

    /// Copy the enclosing block into a new buffer, so it can be moved or
    /// reused without touching the original.
    pub(in crate::app) fn extract_block(&mut self) {
        let Some(e) = self.editor() else { return };
        let (line, _) = e.cursor();
        let text = e.doc.rope.to_string();
        let Some((start, end)) = crate::code_intel::enclosing_block(&text, line) else {
            self.toast("No enclosing block to extract here", ToastKind::Info);
            return;
        };
        let body: String = text
            .split('\n')
            .enumerate()
            .filter(|(i, _)| (start..=end).contains(i))
            .map(|(_, l)| format!("{l}\n"))
            .collect();
        let mut doc = crate::document::Document::from_text(&body, None);
        doc.name_override = Some(format!("extracted-lines-{}-{}.txt", start + 1, end + 1));
        let syntax = e.doc.path.clone();
        let mut editor = Editor::new(doc);
        if let Some(p) = syntax {
            editor.hl = crate::highlight::HighlightCache::new(crate::highlight::detect_syntax(
                Some(&p),
                &body,
            ));
        }
        self.editors.push(editor);
        self.active = self.editors.len() - 1;
        self.focus = Focus::Editor;
        self.toast(
            format!(
                "Extracted lines {}–{} into a new buffer",
                start + 1,
                end + 1
            ),
            ToastKind::Success,
        );
    }

    pub fn bookmark_lines(&self, path: &Path) -> Vec<usize> {
        self.bookmarks
            .iter()
            .filter(|(p, _)| p == path)
            .map(|(_, l)| *l)
            .collect()
    }

    pub(in crate::app) fn toggle_bookmark(&mut self) {
        let Some(e) = self.editor() else { return };
        let Some(path) = e.doc.path.clone() else {
            self.toast("Save the file before bookmarking it", ToastKind::Info);
            return;
        };
        let line = e.cursor().0;
        if let Some(i) = self
            .bookmarks
            .iter()
            .position(|(p, l)| *p == path && *l == line)
        {
            self.bookmarks.remove(i);
            self.toast(
                format!("Bookmark removed (line {})", line + 1),
                ToastKind::Info,
            );
        } else {
            self.bookmarks.push((path, line));
            self.bookmarks.sort();
            self.toast(
                format!("Bookmark set (line {})", line + 1),
                ToastKind::Success,
            );
        }
    }

    pub(in crate::app) fn goto_bookmark(&mut self, forward: bool) {
        if self.bookmarks.is_empty() {
            self.toast("No bookmarks — toggle one first", ToastKind::Info);
            return;
        }
        self.record_nav();
        let cur = self
            .editor()
            .and_then(|e| e.doc.path.clone().map(|p| (p, e.cursor().0)));
        let mut sorted = self.bookmarks.clone();
        sorted.sort();
        let pick = match (&cur, forward) {
            (Some(cur), true) => sorted.iter().find(|b| *b > cur).or_else(|| sorted.first()),
            (Some(cur), false) => sorted
                .iter()
                .rev()
                .find(|b| *b < cur)
                .or_else(|| sorted.last()),
            (None, true) => sorted.first(),
            (None, false) => sorted.last(),
        };
        if let Some((path, line)) = pick.cloned() {
            self.open_file(&path);
            if let Some(e) = self.editor_mut() {
                e.goto_line(line);
                e.scroll_into_view();
            }
            self.focus = Focus::Editor;
        }
    }

    /// (start_line, end_line) the selection touches, or the whole document.
    pub(in crate::app) fn line_span(e: &Editor) -> (usize, usize) {
        if e.sel.is_empty() {
            (0, e.doc.len_lines().saturating_sub(1))
        } else {
            let (a, _) = e.doc.pos(e.sel.start());
            let (b, _) = e.doc.pos(e.sel.end());
            (a, b)
        }
    }

    /// Apply a line transform to the selected lines (or whole document).
    pub(in crate::app) fn transform_selected_lines(&mut self, label: &str, f: impl Fn(Vec<String>) -> Vec<String>) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let (from, to) = Self::line_span(e);
        let text = e.doc.rope.to_string();
        let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
        let to = to.min(lines.len().saturating_sub(1));
        let segment: Vec<String> = lines[from..=to].to_vec();
        let next = f(segment);
        if next == lines[from..=to] {
            self.toast("Nothing to change", ToastKind::Info);
            return;
        }
        lines.splice(from..=to, next);
        let joined = lines.join("\n");
        e.replace_document(&joined);
        self.toast(label.to_owned(), ToastKind::Success);
    }

    pub(in crate::app) fn transform_selection_text(&mut self, label: &str, f: impl Fn(&str) -> String) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let (start, end) = if e.sel.is_empty() {
            match e.word_at(e.sel.head) {
                Some(w) => w,
                None => {
                    self.toast("Select text or put the cursor on a word", ToastKind::Info);
                    return;
                }
            }
        } else {
            (e.sel.start(), e.sel.end())
        };
        let text = e.doc.rope.slice(start..end).to_string();
        let next = f(&text);
        if next == text {
            self.toast("Nothing to change", ToastKind::Info);
            return;
        }
        e.replace_range(start, end, &next);
        e.sel = Selection::new(start, start + next.chars().count());
        self.toast(label.to_owned(), ToastKind::Success);
    }

    pub(in crate::app) fn expand_selection(&mut self) {
        // Remember the pre-expand selection so Shrink Selection (UE-22)
        // can walk back down the same ladder.
        if let Some(e) = self.editor() {
            let entry = (e.doc.id, e.sel.anchor, e.sel.head);
            if self.selection_stack.last() != Some(&entry) {
                self.selection_stack.push(entry);
                if self.selection_stack.len() > 64 {
                    self.selection_stack.remove(0);
                }
            }
        }
        let Some(e) = self.editor_mut() else { return };
        let total = e.doc.rope.len_chars();
        if e.sel.is_empty() {
            if let Some((s, en)) = e.word_at(e.sel.head) {
                e.sel = Selection::new(s, en);
                return;
            }
        }
        let (a, _) = e.doc.pos(e.sel.start());
        let (b, _) = e.doc.pos(e.sel.end());
        let line_start = e.doc.idx(a, 0);
        let line_end = if b + 1 < e.doc.len_lines() {
            e.doc.idx(b + 1, 0).saturating_sub(1)
        } else {
            total
        };
        if e.sel.start() > line_start || e.sel.end() < line_end {
            e.sel = Selection::new(line_start, line_end);
            return;
        }
        // Grow to the enclosing paragraph (blank-line delimited).
        let text = e.doc.rope.to_string();
        let lines: Vec<&str> = text.split('\n').collect();
        let mut top = a;
        while top > 0 && !lines[top - 1].trim().is_empty() {
            top -= 1;
        }
        let mut bottom = b;
        while bottom + 1 < lines.len() && !lines[bottom + 1].trim().is_empty() {
            bottom += 1;
        }
        let p_start = e.doc.idx(top, 0);
        let p_end = if bottom + 1 < e.doc.len_lines() {
            e.doc.idx(bottom + 1, 0).saturating_sub(1)
        } else {
            total
        };
        if p_start < e.sel.start() || p_end > e.sel.end() {
            e.sel = Selection::new(p_start, p_end);
        } else {
            e.sel = Selection::new(0, total);
        }
    }

    pub(in crate::app) fn document_statistics(&mut self) {
        let Some(e) = self.editor() else { return };
        let text = e.doc.rope.to_string();
        let words = text.split_whitespace().count();
        let chars = text.chars().count();
        let lines = e.doc.len_lines();
        let sel = e.selected_text();
        let sel_note = if sel.is_empty() {
            String::new()
        } else {
            format!(
                " · selection {} chars / {} words",
                sel.chars().count(),
                sel.split_whitespace().count()
            )
        };
        self.toast(
            format!("{lines} lines · {words} words · {chars} chars{sel_note}"),
            ToastKind::Info,
        );
    }

    pub(in crate::app) fn format_selection(&mut self) {
        // Built-in fallback formatter for the selection (or document):
        // trim trailing whitespace and normalize leading indentation to
        // the document's indent style. LSP Format Document stays primary.
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let width = match e.doc.indent {
            Indent::Spaces(n) => n.max(1),
            Indent::Tabs => e.doc.tab_width.max(1),
        };
        let to_tabs = matches!(e.doc.indent, Indent::Tabs);
        self.transform_selected_lines("Formatted selection", move |lines| {
            lines
                .into_iter()
                .map(|line| {
                    let trimmed = line.trim_end();
                    let ws_len = trimmed.len() - trimmed.trim_start().len();
                    let (ws, rest) = trimmed.split_at(ws_len);
                    let cols: usize = ws.chars().map(|c| if c == '\t' { width } else { 1 }).sum();
                    let indent = if rest.is_empty() {
                        String::new()
                    } else if to_tabs {
                        format!("{}{}", "\t".repeat(cols / width), " ".repeat(cols % width))
                    } else {
                        " ".repeat(cols)
                    };
                    format!("{indent}{rest}")
                })
                .collect()
        });
    }

    // ---- UE round 2 helpers ----
    pub(in crate::app) fn shrink_selection(&mut self) {
        let Some(id) = self.editor().map(|e| e.doc.id) else {
            return;
        };
        while let Some((doc, anchor, head)) = self.selection_stack.pop() {
            if doc == id {
                if let Some(e) = self.editor_mut() {
                    let total = e.doc.rope.len_chars();
                    e.sel = Selection::new(anchor.min(total), head.min(total));
                }
                return;
            }
        }
        self.toast(
            "Nothing to shrink — expand the selection first",
            ToastKind::Info,
        );
    }

    pub(in crate::app) fn adjust_number(&mut self, delta: i64) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let text = e.doc.rope.to_string();
        let chars: Vec<char> = text.chars().collect();
        let head = e.sel.head.min(chars.len());
        // Find the integer token touching the caret (digits, optional '-').
        let mut start = head;
        while start > 0 && chars[start - 1].is_ascii_digit() {
            start -= 1;
        }
        let mut end = head;
        while end < chars.len() && chars[end].is_ascii_digit() {
            end += 1;
        }
        if start == end {
            self.toast("Put the cursor on a number first", ToastKind::Info);
            return;
        }
        let neg = start > 0
            && chars[start - 1] == '-'
            && (start < 2 || !chars[start - 2].is_alphanumeric());
        let tok_start = if neg { start - 1 } else { start };
        let raw: String = chars[tok_start..end].iter().collect();
        let Ok(value) = raw.parse::<i64>() else {
            self.toast("Number is too large to adjust", ToastKind::Info);
            return;
        };
        let width = end - start;
        let next = value + delta;
        let rendered = if next >= 0 && raw.starts_with('0') && width > 1 {
            format!("{next:0width$}")
        } else {
            next.to_string()
        };
        e.replace_range(tok_start, end, &rendered);
        e.sel = Selection::caret(tok_start + rendered.chars().count());
        self.toast(format!("{raw} -> {rendered}"), ToastKind::Success);
    }

    pub(in crate::app) fn transpose_characters(&mut self) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let total = e.doc.rope.len_chars();
        let head = e.sel.head;
        if total < 2 || head == 0 {
            self.toast("Nothing to transpose here", ToastKind::Info);
            return;
        }
        // VS Code semantics: at end of line swap the last two chars,
        // otherwise swap the char before the caret with the one at it.
        let (a, b) = if head >= total || e.doc.rope.char(head) == '\n' {
            (head - 2, head - 1)
        } else {
            (head - 1, head)
        };
        if e.doc.rope.char(a) == '\n' || e.doc.rope.char(b) == '\n' {
            self.toast("Nothing to transpose here", ToastKind::Info);
            return;
        }
        let ca = e.doc.rope.char(a).to_string();
        let cb = e.doc.rope.char(b).to_string();
        e.replace_range(a, b + 1, &format!("{cb}{ca}"));
        e.sel = Selection::caret(b + 1);
    }

    pub(in crate::app) fn duplicate_selection(&mut self) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        if e.sel.is_empty() {
            self.toast(
                "Select text to duplicate (Duplicate Line covers whole lines)",
                ToastKind::Info,
            );
            return;
        }
        let (start, end) = (e.sel.start(), e.sel.end());
        let text = e.doc.rope.slice(start..end).to_string();
        let n = text.chars().count();
        e.replace_range(end, end, &text);
        e.sel = Selection::new(end, end + n);
        self.toast("Duplicated selection", ToastKind::Success);
    }

    pub(in crate::app) fn ensure_final_newline(&mut self) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let total = e.doc.rope.len_chars();
        if total > 0 && e.doc.rope.char(total - 1) == '\n' {
            self.toast("File already ends with a newline", ToastKind::Info);
            return;
        }
        let head = e.sel.head;
        e.replace_range(total, total, "\n");
        e.sel = Selection::caret(head);
        self.toast("Added final newline", ToastKind::Success);
    }

    pub(in crate::app) fn highlight_all_occurrences(&mut self) {
        let word = self
            .editor()
            .and_then(|e| {
                if e.sel.is_empty() {
                    e.word_at(e.sel.head)
                        .map(|(s, en)| e.doc.rope.slice(s..en).to_string())
                } else {
                    Some(e.selected_text())
                }
            })
            .unwrap_or_default();
        if word.trim().is_empty() || word.contains('\n') {
            self.toast("Put the cursor on a word first", ToastKind::Info);
            return;
        }
        self.find.query = word.clone();
        self.find.query_cursor = word.chars().count();
        self.find.whole_word = true;
        self.find.regex = false;
        self.find.visible = true;
        self.find.show_replace = false;
        self.update_find();
        let n = self.find.matches.len();
        self.toast(format!("{n} occurrence(s) of {word}"), ToastKind::Info);
    }

    /// UE-47/48: jump to the start of the next/previous paragraph
    /// (blank-line-delimited block), landing on its first non-blank line.
    pub(in crate::app) fn goto_paragraph(&mut self, forward: bool) {
        let Some(e) = self.editor() else { return };
        let total = e.doc.len_lines();
        let cur = e.cursor().0;
        let blank = |i: usize| e.doc.line_str(i).trim().is_empty();
        let target = if forward {
            // Skip the rest of this paragraph, then any blank lines.
            let mut i = cur + 1;
            while i < total && !blank(i) {
                i += 1;
            }
            while i < total && blank(i) {
                i += 1;
            }
            (i < total).then_some(i)
        } else {
            // Walk to just above this paragraph's start, skip blanks,
            // then to that paragraph's first line.
            let mut i = cur;
            while i > 0 && !blank(i - 1) {
                i -= 1;
            }
            if i == 0 {
                None
            } else {
                let mut j = i - 1;
                while j > 0 && blank(j) {
                    j -= 1;
                }
                if blank(j) {
                    None
                } else {
                    while j > 0 && !blank(j - 1) {
                        j -= 1;
                    }
                    Some(j)
                }
            }
        };
        match target {
            Some(line) => {
                self.record_nav();
                if let Some(e) = self.editor_mut() {
                    e.goto_line(line);
                    e.scroll_into_view();
                }
                self.focus = Focus::Editor;
            }
            None => self.toast(
                if forward {
                    "No next paragraph"
                } else {
                    "No previous paragraph"
                },
                ToastKind::Info,
            ),
        }
    }

    /// UE-49/50: delete from the caret to the line start/end. At the very
    /// edge, Delete-to-End also eats the newline (joins the next line),
    /// matching VS Code's kill-line behaviour.
    pub(in crate::app) fn delete_to_line_edge(&mut self, to_start: bool) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let head = e.sel.head;
        let (line, _) = e.doc.pos(head);
        let (start, end) = if to_start {
            (e.doc.idx(line, 0), head)
        } else {
            let line_end = e.doc.idx(line, e.doc.line_len(line));
            if head < line_end {
                (head, line_end)
            } else {
                (head, (head + 1).min(e.doc.rope.len_chars()))
            }
        };
        if start >= end {
            self.toast("Nothing to delete here", ToastKind::Info);
            return;
        }
        e.replace_range(start, end, "");
        e.sel = Selection::caret(start);
        e.scroll_into_view();
    }

    /// UE-51: swap the caret line with the next one (the previous one on
    /// the last line); the caret follows its line.
    pub(in crate::app) fn transpose_lines(&mut self) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let total = e.doc.len_lines();
        if total < 2 {
            self.toast("Only one line", ToastKind::Info);
            return;
        }
        let (line, col) = e.cursor();
        let (a, b) = if line + 1 < total {
            (line, line + 1)
        } else {
            (line - 1, line)
        };
        let text_a = e.doc.line_str(a);
        let text_b = e.doc.line_str(b);
        let start = e.doc.idx(a, 0);
        let end = e.doc.idx(b, e.doc.line_len(b));
        e.replace_range(start, end, &format!("{text_b}\n{text_a}"));
        let landed = if line == a { b } else { a };
        e.move_to(landed, col, false);
        e.scroll_into_view();
    }

    /// UE-53/54: pretty-print or minify JSON in the selection, or the
    /// whole document when nothing is selected. Invalid JSON is reported,
    /// never half-applied.
    pub(in crate::app) fn json_selection(&mut self, pretty: bool) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let (start, end) = if e.sel.is_empty() {
            (0, e.doc.rope.len_chars())
        } else {
            (e.sel.start(), e.sel.end())
        };
        let text = e.doc.rope.slice(start..end).to_string();
        let value: Value = match serde_json::from_str(text.trim()) {
            Ok(v) => v,
            Err(err) => {
                self.toast(format!("Not valid JSON: {err}"), ToastKind::Error);
                return;
            }
        };
        let next = if pretty {
            serde_json::to_string_pretty(&value).unwrap_or_default()
        } else {
            serde_json::to_string(&value).unwrap_or_default()
        };
        if next == text.trim() {
            self.toast("JSON already in that form", ToastKind::Info);
            return;
        }
        e.replace_range(start, end, &next);
        e.sel = Selection::new(start, start + next.chars().count());
        self.toast(
            if pretty {
                "Formatted JSON"
            } else {
                "Minified JSON"
            },
            ToastKind::Success,
        );
    }

    /// UE-59: append the selection (or current line) to the agent input
    /// as a fenced block with its file:line provenance, then focus the
    /// agent panel so the user can type the actual question. Nothing is
    /// sent — the user still presses Enter.
    pub(in crate::app) fn send_selection_to_agent(&mut self) {
        let Some(e) = self.editor() else {
            self.toast("Open a file first", ToastKind::Info);
            return;
        };
        let (line, _) = e.cursor();
        let text = if e.sel.is_empty() {
            e.doc.line_str(line)
        } else {
            e.selected_text()
        };
        if text.trim().is_empty() {
            self.toast("Nothing to send — select some code first", ToastKind::Info);
            return;
        }
        let where_ = match &e.doc.path {
            Some(p) => format!(
                "{}:{}",
                crate::search::relative(&self.explorer.root, p),
                line + 1
            ),
            None => format!("untitled:{}", line + 1),
        };
        let block = format!("From {where_}:\n```\n{text}\n```\n");
        if !self.agent.input.is_empty() && !self.agent.input.ends_with('\n') {
            self.agent.input.push('\n');
        }
        self.agent.input.push_str(&block);
        self.agent.cursor = self.agent.input.chars().count();
        self.show_agent = true;
        self.agent_expanded = false;
        self.focus = Focus::Agent;
        self.toast(
            format!("Selection added to agent input ({where_}) — type your question"),
            ToastKind::Success,
        );
    }

    // ---- UE round 4 helpers (UE-61..UE-80) ----

    /// UE-68/69: jump to the next/previous line that differs from the
    /// saved file (the same change markers both gutters paint), wrapping
    /// around the document.
    pub(in crate::app) fn goto_change(&mut self, forward: bool) {
        let (cur, changed) = match self.editor_mut() {
            Some(e) => {
                let cur = e.cursor().0;
                let changed: Vec<usize> = e
                    .line_changes()
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| **c != crate::editor::LineChange::None)
                    .map(|(i, _)| i)
                    .collect();
                (cur, changed)
            }
            None => return,
        };
        if changed.is_empty() {
            self.toast("No unsaved changes in this file", ToastKind::Info);
            return;
        }
        let target = if forward {
            changed
                .iter()
                .copied()
                .find(|l| *l > cur)
                .unwrap_or(changed[0])
        } else {
            changed
                .iter()
                .rev()
                .copied()
                .find(|l| *l < cur)
                .unwrap_or(*changed.last().unwrap())
        };
        self.record_nav();
        if let Some(e) = self.editor_mut() {
            e.goto_line(target);
            e.scroll_into_view();
        }
        self.focus = Focus::Editor;
        self.toast(
            format!(
                "Change {} of {} — line {}",
                changed.iter().position(|l| *l == target).unwrap_or(0) + 1,
                changed.len(),
                target + 1
            ),
            ToastKind::Info,
        );
    }

    /// UE-70: select the blank-line-delimited paragraph under the caret.
    pub(in crate::app) fn select_paragraph(&mut self) {
        let Some(e) = self.editor_mut() else { return };
        let total = e.doc.len_lines();
        let cur = e.cursor().0.min(total.saturating_sub(1));
        if e.doc.line_str(cur).trim().is_empty() {
            self.toast("Put the cursor inside a paragraph first", ToastKind::Info);
            return;
        }
        let mut top = cur;
        while top > 0 && !e.doc.line_str(top - 1).trim().is_empty() {
            top -= 1;
        }
        let mut bottom = cur;
        while bottom + 1 < total && !e.doc.line_str(bottom + 1).trim().is_empty() {
            bottom += 1;
        }
        let start = e.doc.idx(top, 0);
        let end = e.doc.idx(bottom, e.doc.line_len(bottom));
        e.sel = Selection::new(start, end);
        e.scroll_into_view();
    }

    /// UE-71: select the contents of the innermost bracket pair around
    /// the caret (or the pair the caret touches). The scan is bracket-
    /// stack based and does not skip brackets inside strings/comments.
    pub(in crate::app) fn select_inside_brackets(&mut self) {
        let Some(e) = self.editor_mut() else { return };
        let head = e.sel.head;
        let chars: Vec<char> = e.doc.rope.chars().collect();
        let pairs = bracket_pairs(&chars);
        let touching = pairs
            .iter()
            .copied()
            .find(|(open, close)| *open == head || *close == head || *close + 1 == head);
        let enclosing = pairs
            .iter()
            .copied()
            .filter(|(open, close)| *open < head && head <= *close)
            .min_by_key(|(open, close)| close - open);
        match touching.or(enclosing) {
            Some((open, close)) if close > open + 1 => {
                e.sel = Selection::new(open + 1, close);
                e.scroll_into_view();
            }
            Some(_) => self.toast("Nothing inside those brackets", ToastKind::Info),
            None => self.toast("No enclosing brackets here", ToastKind::Info),
        }
    }

    /// UE-74/75: wrap the selection (or word) in a bracket pair, or
    /// unwrap it when it already carries that pair.
    pub(in crate::app) fn wrap_selection(&mut self, label: &str, open: char, close: char) {
        self.transform_selection_text(label, move |t| {
            let inner = t.strip_prefix(open).and_then(|s| s.strip_suffix(close));
            match inner {
                Some(inner) if t.chars().count() >= 2 => inner.to_owned(),
                _ => format!("{open}{t}{close}"),
            }
        });
    }

    /// UE-79/80: insert generated text at the caret, replacing any
    /// selection; the caret lands after the inserted text.
    pub(in crate::app) fn insert_at_caret(&mut self, text: &str, label: &str) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let (start, end) = (e.sel.start(), e.sel.end());
        e.replace_range(start, end, text);
        e.sel = Selection::caret(start + text.chars().count());
        e.scroll_into_view();
        self.toast(label.to_owned(), ToastKind::Success);
    }

    /// UE-91: drop only the active file's bookmarks (UE-21 clears all).
    pub(in crate::app) fn clear_bookmarks_in_file(&mut self) {
        let Some(path) = self.editor().and_then(|e| e.doc.path.clone()) else {
            self.toast("Open a saved file first", ToastKind::Info);
            return;
        };
        let before = self.bookmarks.len();
        self.bookmarks.retain(|(p, _)| p != &path);
        let removed = before - self.bookmarks.len();
        self.save_session();
        self.toast(
            if removed == 0 {
                "No bookmarks in this file".to_owned()
            } else {
                format!("Cleared {removed} bookmark(s) in this file")
            },
            ToastKind::Info,
        );
    }

    /// UE-92/93: copy (or cut) the caret line — or every line the
    /// selection touches — as whole lines, so paste drops them in as
    /// lines. Cut is one undo step via `delete_lines`.
    pub(in crate::app) fn copy_current_line(&mut self, cut: bool) {
        let Some(e) = self.editor() else { return };
        if cut && e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let (a, _) = e.doc.pos(e.sel.start());
        let (b, _) = e.doc.pos(e.sel.end());
        let text: String = (a..=b)
            .map(|l| format!("{}\n", e.doc.line_str(l)))
            .collect();
        let n = b - a + 1;
        self.clipboard.set(text, true);
        if cut {
            if let Some(e) = self.editor_mut() {
                e.delete_lines();
            }
        }
        self.toast(
            format!("{} {n} line(s)", if cut { "Cut" } else { "Copied" }),
            ToastKind::Success,
        );
    }

    /// UE-94: select the word under the caret (the seed for expand /
    /// highlight-occurrences / case transforms).
    pub(in crate::app) fn select_word(&mut self) {
        let Some(e) = self.editor_mut() else { return };
        match e.word_at(e.sel.head) {
            Some((s, en)) => {
                e.sel = Selection::new(s, en);
                e.scroll_into_view();
            }
            None => self.toast("Put the cursor on a word first", ToastKind::Info),
        }
    }

    /// UE-120: select the contents of the innermost quote pair around
    /// the caret on its line (`"..."`, `'...'`, `` `...` ``) — the
    /// quote analogue of Select Inside Brackets (UE-71). Pairing is
    /// sequential per quote character on the line, not syntax-aware:
    /// apostrophes in prose can pair up.
    pub(in crate::app) fn select_inside_quotes(&mut self) {
        let Some(e) = self.editor_mut() else { return };
        let (line, col) = e.cursor();
        let text = e.doc.line_str(line);
        match inside_quotes(&text, col) {
            Some((open, close)) => {
                let start = e.doc.idx(line, open + 1);
                let end = e.doc.idx(line, close);
                e.sel = Selection::new(start, end);
                e.scroll_into_view();
            }
            None => self.toast("No enclosing quotes on this line", ToastKind::Info),
        }
    }

    /// UE-142/143: the selection, or the word under the caret, for the
    /// copy-as commands that work on a word (UE-140's rule).
    pub(in crate::app) fn selection_or_word_text(&self) -> Option<String> {
        let e = self.editor()?;
        if e.sel.is_empty() {
            let (s, en) = e.word_at(e.sel.head)?;
            Some(e.doc.rope.slice(s..en).to_string())
        } else {
            Some(e.selected_text())
        }
    }

    pub(in crate::app) fn transform_lines(&mut self, dedupe: bool) {
        let Some(e) = self.editor_mut() else { return };
        let text = e.doc.rope.to_string();
        let (from, to) = if e.sel.start() == e.sel.end() {
            (0, text.split('\n').count().saturating_sub(1))
        } else {
            let (a, _) = e.doc.pos(e.sel.start().min(e.sel.end()));
            let (b, _) = e.doc.pos(e.sel.start().max(e.sel.end()));
            (a, b)
        };
        let next = if dedupe {
            crate::code_intel::dedupe_lines(&text, from, to)
        } else {
            crate::code_intel::sort_lines(&text, from, to)
        };
        if next == text {
            self.toast("Nothing to change", ToastKind::Info);
            return;
        }
        let changed = text
            .split('\n')
            .count()
            .saturating_sub(next.split('\n').count());
        e.replace_document(&next);
        self.toast(
            if dedupe {
                format!("Removed {changed} duplicate line(s)")
            } else {
                format!("Sorted lines {}–{}", from + 1, to + 1)
            },
            ToastKind::Success,
        );
    }

    pub(in crate::app) fn copy_symbol_path(&mut self) {
        let Some(word) = self.symbol_under_caret() else {
            self.toast("Put the cursor on a name first", ToastKind::Info);
            return;
        };
        let Some(e) = self.editor() else { return };
        let rel = e
            .doc
            .path
            .as_ref()
            .map(|p| crate::search::relative(&self.explorer.root, p))
            .unwrap_or_else(|| e.doc.name());
        let line = e.cursor().0 + 1;
        let text = format!("{rel}:{line} {}", word.text);
        self.clipboard.set(text.clone(), false);
        self.toast(format!("Copied {text}"), ToastKind::Success);
    }

    pub(in crate::app) fn convert_indent(&mut self, to_tabs: bool) {
        let Some(e) = self.editor_mut() else { return };
        let width = match e.doc.indent {
            Indent::Spaces(n) => n,
            Indent::Tabs => e.doc.tab_width,
        };
        let text = e.doc.rope.to_string();
        let converted: Vec<String> = text
            .split('\n')
            .map(|line| {
                let ws: String = line
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .collect();
                let cols: usize = ws.chars().map(|c| if c == '\t' { width } else { 1 }).sum();
                let new_ws = if to_tabs {
                    format!("{}{}", "\t".repeat(cols / width), " ".repeat(cols % width))
                } else {
                    " ".repeat(cols)
                };
                format!("{new_ws}{}", &line[ws.len()..])
            })
            .collect();
        let new = converted.join("\n");
        let head = e.sel.head;
        e.replace_range(0, e.doc.rope.len_chars(), &new);
        e.sel = Selection::caret(head.min(e.doc.rope.len_chars()));
        e.doc.indent = if to_tabs {
            Indent::Tabs
        } else {
            Indent::Spaces(width)
        };
    }

    /// Toggle the agent panel between docked and full-window. Expanding hides
    /// the editor behind the panel and focuses the agent; collapsing gives the
    /// editor back.
    pub(in crate::app) fn toggle_agent_expanded(&mut self) {
        if self.compact {
            // On phones the agent already fills the screen; expanding is a no-op.
            return;
        }
        self.agent_expanded = !self.agent_expanded;
        if self.agent_expanded {
            self.show_agent = true;
            self.focus = Focus::Agent;
        } else if self.focus == Focus::Agent {
            self.focus = if self.editors.is_empty() {
                Focus::Explorer
            } else {
                Focus::Editor
            };
        }
    }
}
