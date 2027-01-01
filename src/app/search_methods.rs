//! App methods: search (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn find_related(&mut self) {
        let seed = match self
            .editor()
            .map(|e| e.selected_text())
            .filter(|s| !s.trim().is_empty())
        {
            Some(seed) => seed,
            None => match self.editor().and_then(|e| {
                crate::code_intel::word_at(&e.doc.line_str(e.cursor().0), e.cursor().1)
            }) {
                Some(w) => w.text,
                None => {
                    self.toast(
                        "Select some code (or put the cursor on a name) to find related code",
                        ToastKind::Info,
                    );
                    return;
                }
            },
        };

        // Gather candidate chunks from the project plus unsaved buffers.
        // The override lookup runs once per project file, so index the
        // buffers by path (first buffer wins per path, as the previous
        // linear find did) instead of scanning the list per file and
        // cloning the winning text.
        let mut overrides: std::collections::HashMap<PathBuf, String> =
            std::collections::HashMap::new();
        for (p, t) in self.buffer_overrides() {
            overrides.entry(p).or_insert(t);
        }
        let mut files_with_text: Vec<(PathBuf, String)> = Vec::new();
        let files = self.cached_project_files(4000).to_vec();
        let max = self.autofix.max_file_bytes as usize;
        for rel in &files {
            let path = self.explorer.root.join(rel);
            if crate::credentials::is_private_path(&path) {
                continue;
            }
            if let Some(text) = overrides.get(&path) {
                if text.len() <= max {
                    files_with_text.push((path, text.clone()));
                }
            } else if let Ok(text) = std::fs::read_to_string(&path)
                && text.len() <= max
            {
                files_with_text.push((path, text));
            }
        }
        if files_with_text.is_empty() {
            self.toast("No files to search in this project", ToastKind::Info);
            return;
        }
        // Hybrid retrieval over the persistent workspace index: unchanged
        // chunks reuse their stored vectors, so repeat searches embed only
        // what changed. The local server (chat + embeddings) starts on
        // demand if it is not already running.
        let http = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(300)))
            .build()
            .new_agent();
        let mut endpoint = crate::provider::local_endpoint(&self.preferences.agent);
        let model =
            crate::local_server::embedding_model_for(&self.preferences.agent.embedding_model);
        let root = self.explorer.root.clone();
        let retrieval = self.preferences.agent.retrieval.clone();
        let build = |http: &ureq::Agent, endpoint: &str| {
            crate::embeddings::build_or_refresh(
                http,
                endpoint,
                &model,
                &root,
                &files_with_text,
                &retrieval,
            )
        };
        let index = match build(&http, &endpoint) {
            Ok(index) => index,
            Err(first) => {
                let cancel = std::sync::atomic::AtomicBool::new(false);
                match crate::local_server::ensure_running(
                    &http,
                    &endpoint,
                    &self.preferences.agent.model,
                    &self.preferences.agent.embedding_model,
                    &self.preferences.agent.onnx,
                    &self.preferences.agent.python_command,
                    || cancel.load(std::sync::atomic::Ordering::SeqCst),
                    |_| {},
                ) {
                    Ok(ensured) => {
                        if let Some(notice) = ensured.notice {
                            self.toast(notice, ToastKind::Info);
                        }
                        // The server may have shifted ports when another
                        // app owned the configured one.
                        endpoint = ensured.endpoint;
                        match build(&http, &endpoint) {
                            Ok(index) => index,
                            Err(e) => {
                                self.toast(e, ToastKind::Error);
                                return;
                            }
                        }
                    }
                    Err(_) => {
                        self.toast(first, ToastKind::Error);
                        return;
                    }
                }
            }
        };
        let query_vector = match crate::embeddings::embed_texts(
            &http,
            &endpoint,
            &model,
            std::slice::from_ref(&seed),
            "query",
        ) {
            Ok(mut vectors) if !vectors.is_empty() => vectors.remove(0),
            Ok(_) => {
                self.toast("Embedding server returned no vector", ToastKind::Error);
                return;
            }
            Err(e) => {
                self.toast(e, ToastKind::Error);
                return;
            }
        };
        let hits = crate::embeddings::maybe_rerank(
            &http,
            &endpoint,
            &self.preferences.agent.onnx.rerank_model,
            &seed,
            index.search(&query_vector, &seed, 40),
        );
        if hits.is_empty() {
            self.toast(
                format!(
                    "Nothing semantically close to that ({} chunks indexed)",
                    index.len()
                ),
                ToastKind::Info,
            );
            return;
        }
        let mut items = Vec::new();
        let mut hints = Vec::new();
        let mut locations = Vec::new();
        for hit in &hits {
            let rel = crate::search::relative(&self.explorer.root, &hit.chunk.path);
            let first = hit.chunk.text.lines().next().unwrap_or("").trim();
            items.push(format!(
                "{rel}:{}-{}  {first}",
                hit.chunk.start_line + 1,
                hit.chunk.end_line + 1
            ));
            hints.push(format!("{:.0}% related", hit.score * 100.0));
            locations.push(crate::code_intel::Location {
                path: hit.chunk.path.clone(),
                line: hit.chunk.start_line,
                col: 0,
                preview: first.to_string(),
                definition: false,
            });
        }
        self.management.locations = locations;
        self.palette = Some(Palette {
            mode: PaletteMode::Locations,
            items,
            hints,
            filtered: (0..self.management.locations.len())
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

    /// List every use: language server first, built-in fallback.
    pub(in crate::app) fn find_references(&mut self, definitions_only: bool) {
        let Some(word) = self.symbol_under_caret() else {
            self.toast("Put the cursor on a name first", ToastKind::Info);
            return;
        };
        if !definitions_only && self.lsp_navigate("textDocument/references", &word.text) {
            return;
        }
        self.find_references_fallback(&word.text, definitions_only);
    }

    pub(crate) fn find_references_fallback(&mut self, word_text: &str, definitions_only: bool) {
        let word = crate::code_intel::Word {
            text: word_text.to_string(),
            start: 0,
            end: word_text.chars().count(),
            kind: crate::code_intel::SymbolKind::Variable,
        };
        let overrides = self.buffer_overrides();
        let locations = match crate::code_intel::project_references(
            &self.explorer.root,
            &word.text,
            &overrides,
            500,
        ) {
            Ok(l) => l,
            Err(e) => {
                self.toast(e, ToastKind::Error);
                return;
            }
        };
        let shown: Vec<crate::code_intel::Location> = locations
            .into_iter()
            .filter(|l| !definitions_only || l.definition)
            .collect();
        if shown.is_empty() {
            self.toast(
                format!("No references to {} found in this project", word.text),
                ToastKind::Info,
            );
            return;
        }
        let mut items = Vec::new();
        let mut hints = Vec::new();
        self.management.locations = shown.clone();
        for (i, loc) in shown.iter().enumerate() {
            let rel = crate::search::relative(&self.explorer.root, &loc.path);
            items.push(format!("{rel}:{}  {}", loc.line + 1, loc.preview.trim()));
            hints.push(if loc.definition {
                format!("definition · {} of {}", i + 1, shown.len())
            } else {
                format!("{} of {}", i + 1, shown.len())
            });
        }
        self.palette = Some(Palette {
            mode: PaletteMode::Locations,
            items,
            hints,
            filtered: (0..self.management.locations.len())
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

    // ================================================================ find

    pub(in crate::app) fn find_field(&mut self) -> (&mut String, &mut usize) {
        if self.find.on_replace {
            (&mut self.find.replace, &mut self.find.replace_cursor)
        } else {
            (&mut self.find.query, &mut self.find.query_cursor)
        }
    }

    pub(in crate::app) fn find_regex(&self) -> Option<Regex> {
        let f = &self.find;
        if f.query.is_empty() {
            return None;
        }
        let mut pat = if f.regex {
            f.query.clone()
        } else {
            regex::escape(&f.query)
        };
        if f.whole_word {
            pat = format!(r"\b(?:{pat})\b");
        }
        RegexBuilder::new(&pat)
            .case_insensitive(!f.case_sensitive)
            .multi_line(true)
            .build()
            .ok()
    }

    /// Whether the current find pattern provably cannot match a string
    /// containing '\n', so update_find may scan line by line. Conservative:
    /// anything doubtful returns false and the whole-text scan runs, so the
    /// match set is always exactly the whole-text scan's.
    pub(in crate::app) fn find_pattern_line_safe(&self) -> bool {
        let f = &self.find;
        if !f.regex {
            // The pattern is the escaped literal query; it can only match
            // a newline if the query itself contains one.
            return !f.query.contains('\n');
        }
        let q = &f.query;
        // Constructs that can match a newline: a literal newline, any
        // character class (negated classes match '\n', ranges may span
        // it), \n, \s, \W, unicode properties, hex/unicode escapes naming
        // U+000A, and the dot-all flag in any (?...) group.
        if q.contains('\n') || q.contains('[') {
            return false;
        }
        let bytes = q.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\\' => {
                    match bytes.get(i + 1) {
                        Some(b'n') | Some(b's') | Some(b'W') | Some(b'p') | Some(b'P') => {
                            return false;
                        }
                        Some(kind @ (b'x' | b'u' | b'U')) => {
                            let rest = &q[i + 2..];
                            let digits: String = if rest.starts_with('{') {
                                rest.strip_prefix('{')
                                    .unwrap_or(rest)
                                    .chars()
                                    .take_while(|c| *c != '}')
                                    .collect()
                            } else {
                                let n = match kind {
                                    b'x' => 2,
                                    b'u' => 4,
                                    _ => 8,
                                };
                                rest.chars()
                                    .take(n)
                                    .take_while(|c| c.is_ascii_hexdigit())
                                    .collect()
                            };
                            if u32::from_str_radix(&digits, 16) == Ok(0x0a) {
                                return false;
                            }
                        }
                        _ => {}
                    }
                    i += 2;
                }
                b'(' if bytes.get(i + 1) == Some(&b'?') => {
                    // Flag group ((?i), (?s), (?i-s)…): dot-all counts
                    // unless the 's' flag is disabled after '-'.
                    let rest = &q[i + 2..];
                    let end = rest.find(')').unwrap_or(rest.len());
                    let flags = &rest[..end];
                    let (on, off) = flags.split_once('-').unwrap_or((flags, ""));
                    if on.contains('s') && !off.contains('s') {
                        return false;
                    }
                    i += 2;
                }
                _ => i += 1,
            }
        }
        true
    }

    /// Recompute matches if the query, options or document changed.
    pub fn update_find(&mut self) {
        let Some(e) = self.editors.get(self.active) else {
            self.find.matches.clear();
            return;
        };
        let key = (
            self.find.query.clone(),
            self.find.case_sensitive,
            self.find.whole_word,
            self.find.regex,
            e.doc.version,
            self.active,
        );
        if self.find.key.as_ref() == Some(&key) {
            return;
        }
        self.find.key = Some(key);
        self.find.matches.clear();
        self.find.error = false;
        if self.find.query.is_empty() {
            self.find.current = None;
            return;
        }
        let Some(re) = self.find_regex() else {
            self.find.error = true;
            return;
        };
        let rope = &e.doc.rope;
        if self.find_pattern_line_safe() {
            Self::scan_find_matches(&mut self.find.matches, rope, &re);
        } else {
            let text = rope.to_string();
            for m in re.find_iter(&text).take(100_000) {
                if m.start() == m.end() {
                    continue;
                }
                self.find
                    .matches
                    .push((rope.byte_to_char(m.start()), rope.byte_to_char(m.end())));
            }
        }
        let head = e.sel.start();
        self.find.current = self
            .find
            .matches
            .iter()
            .position(|(s, _)| *s >= head)
            .or((!self.find.matches.is_empty()).then_some(0));
    }

    pub(in crate::app) fn find_jump(&mut self, forward: bool, from_selection_start: bool) {
        let Some(e) = self.editors.get_mut(self.active) else {
            return;
        };
        let m = &self.find.matches;
        if m.is_empty() {
            return;
        }
        let pos = if from_selection_start {
            e.sel.start()
        } else if forward {
            e.sel.end()
        } else {
            e.sel.start()
        };
        let idx = if forward {
            m.iter().position(|(s, _)| *s >= pos).unwrap_or(0)
        } else {
            m.iter().rposition(|(s, _)| *s < pos).unwrap_or(m.len() - 1)
        };
        let (s, en) = m[idx];
        e.sel = Selection::new(s, en);
        self.find.current = Some(idx);
        let (line, _) = e.cursor();
        if line < e.scroll_line || line >= e.scroll_line + e.view_height {
            e.center_on_cursor();
        }
        e.scroll_into_view();
    }

    pub(in crate::app) fn find_key(&mut self, code: KeyCode, ctrl: bool, shift: bool, alt: bool) {
        match (code, ctrl, alt) {
            (KeyCode::Esc, ..) => {
                self.find.visible = false;
                self.focus = Focus::Editor;
                return;
            }
            (KeyCode::Char('c'), _, true) => self.find.case_sensitive = !self.find.case_sensitive,
            (KeyCode::Char('w'), _, true) => self.find.whole_word = !self.find.whole_word,
            (KeyCode::Char('r'), _, true) => self.find.regex = !self.find.regex,
            (KeyCode::Enter, true, _) | (KeyCode::Char('a'), _, true) if self.find.on_replace => {
                self.replace_all();
                return;
            }
            (KeyCode::Enter, ..) => {
                self.update_find();
                if self.find.on_replace {
                    self.replace_one();
                } else {
                    self.find_jump(!shift, false);
                }
                return;
            }
            (KeyCode::Tab, ..)
            | (KeyCode::BackTab, ..)
            | (KeyCode::Down, ..)
            | (KeyCode::Up, ..) => {
                if self.find.show_replace {
                    self.find.on_replace = !self.find.on_replace;
                }
                return;
            }
            _ => {
                let selected =
                    std::mem::take(&mut self.find.query_selected) && !self.find.on_replace;
                if selected
                    && matches!(
                        code,
                        KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete
                    )
                {
                    self.find.query.clear();
                    self.find.query_cursor = 0;
                    if !matches!(code, KeyCode::Char(_)) {
                        self.update_find();
                        return;
                    }
                }
                let (field, cur) = self.find_field();
                match code {
                    KeyCode::Left => *cur = cur.saturating_sub(1),
                    KeyCode::Right => *cur = (*cur + 1).min(field.chars().count()),
                    KeyCode::Home => *cur = 0,
                    KeyCode::End => *cur = field.chars().count(),
                    KeyCode::Backspace if ctrl => {
                        field.clear();
                        *cur = 0;
                    }
                    KeyCode::Backspace => {
                        if *cur > 0 {
                            let b = byte_at(field, *cur - 1);
                            field.remove(b);
                            *cur -= 1;
                        }
                    }
                    KeyCode::Delete => {
                        if *cur < field.chars().count() {
                            let b = byte_at(field, *cur);
                            field.remove(b);
                        }
                    }
                    KeyCode::Char(c) if !ctrl && !alt => {
                        let b = byte_at(field, *cur);
                        field.insert(b, c);
                        *cur += 1;
                    }
                    _ => return,
                }
                if self.find.on_replace {
                    return;
                }
            }
        }
        self.update_find();
        self.find_jump(true, true);
    }

    pub(in crate::app) fn replace_one(&mut self) {
        if self.editor().is_some_and(|e| e.doc.is_read_only()) {
            self.toast(
                "Preview is read-only; open a text member to edit",
                ToastKind::Info,
            );
            return;
        }
        let Some(i) = self.find.current else { return };
        let Some(&(s, en)) = self.find.matches.get(i) else {
            return;
        };
        let replacement = self.expand_replacement(s, en);
        if let Some(e) = self.editors.get_mut(self.active) {
            if e.sel.start() == s && e.sel.end() == en {
                e.replace_range(s, en, &replacement);
            } else {
                e.sel = Selection::caret(s);
            }
        }
        self.update_find();
        self.find_jump(true, false);
    }

    pub(in crate::app) fn expand_replacement(&self, s: usize, e: usize) -> String {
        if !self.find.regex {
            return self.find.replace.clone();
        }
        let (Some(re), Some(ed)) = (self.find_regex(), self.editor()) else {
            return self.find.replace.clone();
        };
        let text = ed.doc.rope.slice(s..e).to_string();
        re.replace(&text, self.find.replace.as_str()).into_owned()
    }

    pub(in crate::app) fn replace_all(&mut self) {
        if self.editor().is_some_and(|e| e.doc.is_read_only()) {
            self.toast(
                "Preview is read-only; open a text member to edit",
                ToastKind::Info,
            );
            return;
        }
        self.update_find();
        let ranges = self.find.matches.clone();
        let n = ranges.len();
        if n == 0 {
            return;
        }
        if self.find.regex {
            let reps: Vec<String> = ranges
                .iter()
                .map(|(s, e)| self.expand_replacement(*s, *e))
                .collect();
            if let Some(e) = self.editors.get_mut(self.active) {
                for ((s, en), r) in ranges.iter().zip(reps.iter()).rev() {
                    e.replace_range(*s, *en, r);
                }
            }
        } else {
            let rep = self.find.replace.clone();
            if let Some(e) = self.editors.get_mut(self.active) {
                e.replace_all(&ranges, &rep);
            }
        }
        self.update_find();
        self.toast(format!("Replaced {n} occurrence(s)"), ToastKind::Success);
    }

    // ========================================================== find in files

    /// Open the project-wide search panel. A single-line selection becomes
    /// the query, like Visual Studio.
    pub fn open_search(&mut self, replace: bool) {
        let already_open = self.search.visible && self.focus == Focus::Search;
        self.find.visible = false;
        self.search.visible = true;
        self.search.replace = replace;
        if replace {
            self.search.options.content = true;
        }
        if self.focus != Focus::Search {
            if let Some(e) = self.editor() {
                let text = e.selected_text();
                if !text.is_empty() && !text.contains(['\n', '\r']) && text.len() <= 200 {
                    self.search.query = text;
                    self.search.query_cursor = self.search.query.chars().count();
                    self.search.query_selected = true;
                }
            }
            self.search.field = SearchField::Query;
        }
        if !replace && self.search.field == SearchField::Replace {
            self.search.field = SearchField::Query;
        }
        // Ctrl+Shift+H on an open search moves on to the replacement.
        if already_open && replace && self.search.field == SearchField::Query {
            self.search.field = SearchField::Replace;
        }
        self.focus = Focus::Search;
        // A full-screen agent sheet must not obscure a newly opened search.
        if self.compact {
            self.show_agent = false;
            self.show_sidebar = false;
        }
        self.search.key = None;
        self.update_search();
    }

    pub(in crate::app) fn close_search(&mut self) {
        self.cancel_search();
        self.search.job = None;
        self.persist_search_preferences();
        self.search.visible = false;
        self.focus = if self.editors.is_empty() {
            Focus::Explorer
        } else {
            Focus::Editor
        };
    }

    pub(in crate::app) fn search_field_mut(&mut self) -> (&mut String, &mut usize) {
        match self.search.field {
            SearchField::Replace if self.search.replace => (
                &mut self.search.replacement,
                &mut self.search.replace_cursor,
            ),
            SearchField::Root => (&mut self.search.root, &mut self.search.root_cursor),
            SearchField::Dirs => (&mut self.search.dirs, &mut self.search.dirs_cursor),
            SearchField::Filter => (&mut self.search.filter, &mut self.search.filter_cursor),
            SearchField::Limit => (&mut self.search.limit_input, &mut self.search.limit_cursor),
            _ => (&mut self.search.query, &mut self.search.query_cursor),
        }
    }

    pub(in crate::app) fn search_query(&self) -> search::Query {
        search::Query {
            text: self.search.query.clone(),
            case_sensitive: self.search.case_sensitive,
            whole_word: self.search.whole_word,
            regex: self.search.regex,
        }
    }

    pub(in crate::app) fn search_regex(&mut self) -> Option<Regex> {
        let q = self.search_query();
        if q.is_empty() {
            return None;
        }
        match q.compile() {
            Ok(re) => Some(re),
            Err(e) => {
                self.toast(format!("Invalid pattern: {e}"), ToastKind::Error);
                None
            }
        }
    }

    /// Schedule a debounced search. No filesystem work or worker join occurs
    /// on the UI thread. Every new keystroke cancels the previous generation.
    pub fn update_search(&mut self) {
        if !self.search.visible {
            return;
        }
        let q = self.search_query();
        let mut versions = self.editors.len() as u64;
        for e in &self.editors {
            if let Some(p) = &e.doc.path {
                let mut h = DefaultHasher::new();
                p.hash(&mut h);
                e.doc.version.hash(&mut h);
                versions = versions.rotate_left(9) ^ h.finish();
            }
        }
        if self.search.field == SearchField::Limit {
            match self.search.limit_input.parse::<usize>() {
                Ok(n) if (1..=search::MAX_RESULT_LIMIT).contains(&n) => {
                    self.search.options.max_results = n;
                    self.search.limit_error = false;
                }
                _ => self.search.limit_error = true,
            }
        }
        let key = SearchKey {
            query: q,
            filters: self.search.filter.clone(),
            dirs: self.search.dirs.clone(),
            root: self.search.root.clone(),
            options: self.search.options,
            versions,
            project: self.explorer.root.clone(),
        };
        if self.search.key.as_ref() == Some(&key) {
            return;
        }
        self.search.job = None; // Drop cancels, never joins.
        self.search.key = Some(key);
        self.search.results = search::Results::default();
        self.search.rows_version = self.search.rows_version.wrapping_add(1);
        self.search.error = false;
        self.search.error_message = None;
        self.search.selected = None;
        self.search.scroll = 0;
        self.search.collapsed.clear();
        self.search.root_path = search::resolve_root(&self.explorer.root, &self.search.root);
        self.search.missing_root = false;
        self.search.pending_since = Some(Instant::now());
        if self.search.limit_error
            || self.search.query.is_empty()
            || !self.search.options.any_target()
        {
            self.search.pending_since = None;
            return;
        }
        if let Err(e) = self.search.key.as_ref().unwrap().query.compile() {
            self.search.error = true;
            self.search.error_message = Some(e.to_string());
            self.search.pending_since = None;
        }
        // The event loop starts this generation after 120 ms of quiet typing.
        // No sleep or filesystem scan happens in the key handler.
    }

    pub(in crate::app) fn start_search_if_due(&mut self) {
        let Some(at) = self.search.pending_since else {
            return;
        };
        if at.elapsed() < Duration::from_millis(120) {
            return;
        }
        let Some(key) = &self.search.key else {
            return;
        };
        let overrides = self
            .editors
            .iter()
            .filter_map(|e| {
                (!e.doc.is_read_only())
                    .then_some(e.doc.path.as_ref()?)
                    .map(|p| (p.clone(), e.doc.rope.to_string()))
            })
            .collect();
        let filter = search::FilterSet::parse_parts(&key.dirs, &key.filters);
        match search::search_async(
            &self.search.root_path,
            &key.query,
            &filter,
            &overrides,
            key.options,
        ) {
            Ok(job) => self.search.job = Some(job),
            Err(e) => {
                self.search.error = true;
                self.search.error_message = Some(e.to_string());
            }
        }
        self.search.pending_since = None;
    }

    /// Nonblocking progress/result delivery, including a bounded merge budget.
    pub fn pump_search(&mut self) -> bool {
        self.start_search_if_due();
        let Some(job) = &mut self.search.job else {
            return false;
        };
        let changed = job.pump(&mut self.search.results);
        if changed {
            self.search.rows_version = self.search.rows_version.wrapping_add(1);
        }
        if let Some(error) = &job.error {
            self.search.error = true;
            self.search.error_message = Some(error.clone());
            self.search.missing_root = error.starts_with("Folder does not exist:");
        }
        if self.search.selected.is_none() {
            self.search.selected = self.first_search_hit();
        }
        changed
    }

    /// Blocking convenience for headless tests/tools, never called by the UI.
    pub fn finish_search(&mut self) {
        self.search.pending_since = Some(Instant::now() - Duration::from_millis(120));
        self.pump_search();
        while self.search.job.as_ref().is_some_and(|j| j.running) {
            self.pump_search();
            std::thread::yield_now();
        }
        self.pump_search();
    }

    pub fn search_running(&self) -> bool {
        self.search.pending_since.is_some() || self.search.job.as_ref().is_some_and(|j| j.running)
    }

    pub fn search_progress_label(&self) -> String {
        if self.search.limit_error {
            return "Result limit must be 1–100000".into();
        }
        if let Some(e) = &self.search.error_message {
            return format!("Search error: {e}");
        }
        if !self.search.options.any_target() {
            return "Choose content, file names, or directory names".into();
        }
        if self.search.query.is_empty() {
            return "Search content, file names, and directory names".into();
        }
        let p = self.search.job.as_ref().map(|j| &j.progress);
        let scanned = p.map_or(self.search.results.scanned, |p| p.scanned);
        let visited = p.map_or(self.search.results.visited, |p| p.visited);
        if self.search_running() {
            let spinner = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
            let frame = self.search.job.as_ref().map_or(0, |j| {
                (j.elapsed().as_millis() / 100) as usize % spinner.len()
            });
            let current = p.map(|p| p.current.as_str()).unwrap_or("");
            return format!(
                "{} Searching · {} results · {} files · {}",
                spinner[frame], self.search.results.matches, scanned, current
            );
        }
        if let Some(job) = &self.search.job
            && job.is_cancelled()
            && !self.search.results.truncated
        {
            return format!(
                "Stopped · {} partial results · {} files scanned",
                self.search.results.matches, scanned
            );
        }
        let mut label = format!(
            "{} match{} in {} file{} · {} scanned",
            self.search.results.matches,
            if self.search.results.matches == 1 {
                ""
            } else {
                "es"
            },
            self.search.results.files.len(),
            if self.search.results.files.len() == 1 {
                ""
            } else {
                "s"
            },
            scanned
        );
        if self.search.results.truncated {
            label.push_str(" · limit reached — raise limit or narrow filters");
        }
        if self.search.results.skipped_binary > 0 {
            label.push_str(&format!(
                " · {} binary skipped",
                self.search.results.skipped_binary
            ));
        }
        if self.search.results.skipped_large > 0 {
            label.push_str(&format!(
                " · {} oversized skipped",
                self.search.results.skipped_large
            ));
        }
        if !self.search.results.warnings.is_empty() {
            label.push_str(&format!(
                " · {}+ warnings",
                self.search.results.warnings.len()
            ));
        }
        if visited == 0 && self.search.results.matches == 0 {
            label = "No results · check the root and filters".into();
        }
        label
    }

    pub(in crate::app) fn persist_search_preferences(&mut self) {
        let mut prefs = self.preferences.clone();
        prefs.search.max_results = self.search.options.max_results;
        prefs.search.ignore_binary = self.search.options.ignore_binary;
        if prefs.search != self.preferences.search
            && let Err(e) = self.save_preferences(prefs)
        {
            self.toast(
                format!("Search preference not saved: {e:#}"),
                ToastKind::Error,
            );
        }
    }

    pub(in crate::app) fn search_replacement_ready(&mut self) -> bool {
        self.update_search();
        if self.search_running() || self.search.key.is_none() || self.search.error {
            self.toast(
                "Wait for a valid, completed content search before replacing",
                ToastKind::Info,
            );
            return false;
        }
        if !self.search.options.content {
            self.toast(
                "Enable Content to replace text; names are never renamed",
                ToastKind::Info,
            );
            return false;
        }
        if self.search.results.truncated {
            self.toast(
                "Raise the result limit or narrow filters before replacing; the list is capped",
                ToastKind::Info,
            );
            return false;
        }
        true
    }

    pub(in crate::app) fn toggle_replace_search(&mut self) {
        let replace = !self.search.replace;
        self.search.replace = replace;
        if replace {
            self.search.options.content = true;
        }
        if !replace && self.search.field == SearchField::Replace {
            self.search.field = SearchField::Query;
        }
        self.update_search();
    }

    pub(in crate::app) fn refresh_search(&mut self) {
        self.search.key = None;
        self.update_search();
        // F5/Refresh is explicit, so bypass typing debounce.
        self.search.pending_since = Some(Instant::now() - Duration::from_millis(120));
        self.start_search_if_due();
    }

    pub(in crate::app) fn cancel_search(&mut self) {
        if let Some(job) = &self.search.job {
            job.cancel();
        }
        self.search.pending_since = None;
    }

    pub(in crate::app) fn first_search_hit(&self) -> Option<(usize, usize)> {
        self.search
            .results
            .files
            .iter()
            .position(|f| !f.matches.is_empty())
            .map(|fi| (fi, 0))
    }

    /// Run `f` with the flat-row layout of the results list: the header
    /// row offset of each file, and the total row count (a header per
    /// file, then its matches unless the file is collapsed). Rebuilt
    /// only when results or the collapsed set changed (rows_version);
    /// navigation and rendering call this on every move/frame.
    pub(in crate::app) fn with_search_rows<R>(&self, f: impl FnOnce(&[usize], usize) -> R) -> R {
        {
            let cache = self.search.rows_cache.borrow();
            if let Some((v, offsets, total)) = &*cache
                && *v == self.search.rows_version
            {
                return f(offsets, *total);
            }
        }
        let mut offsets = Vec::with_capacity(self.search.results.files.len());
        let mut offset = 0;
        for file in &self.search.results.files {
            offsets.push(offset);
            offset += 1 + if self.search.collapsed.contains(&file.path) {
                0
            } else {
                file.matches.len()
            };
        }
        let total = offset;
        let out = f(&offsets, total);
        *self.search.rows_cache.borrow_mut() = Some((self.search.rows_version, offsets, total));
        out
    }

    pub fn search_row_count(&self) -> usize {
        self.with_search_rows(|_, total| total)
    }

    /// Virtualized list: allocate only the rows actually visible, even at
    /// 100,000 results. Binary search locates the first file in O(log files).
    pub fn search_visible_rows(&self, start: usize, count: usize) -> Vec<(usize, Option<usize>)> {
        if count == 0 {
            return Vec::new();
        }
        self.with_search_rows(|offsets, _| {
            if offsets.is_empty() {
                return Vec::new();
            }
            let mut fi = offsets
                .partition_point(|&offset| offset <= start)
                .saturating_sub(1);
            let mut out = Vec::with_capacity(count);
            for row in start..start.saturating_add(count) {
                while fi + 1 < offsets.len() && row >= offsets[fi + 1] {
                    fi += 1;
                }
                if fi >= offsets.len() {
                    break;
                }
                let delta = row - offsets[fi];
                let f = &self.search.results.files[fi];
                if delta > f.matches.len() || (delta > 0 && self.search.collapsed.contains(&f.path))
                {
                    break;
                }
                out.push((fi, delta.checked_sub(1)));
            }
            out
        })
    }

    pub fn search_row_position(&self, fi: usize, mi: usize) -> Option<usize> {
        let f = self.search.results.files.get(fi)?;
        let collapsed = self.search.collapsed.contains(&f.path);
        self.with_search_rows(|offsets, _| {
            let offset = offsets[fi];
            if collapsed {
                Some(offset)
            } else {
                Some(offset + 1 + mi)
            }
        })
    }

    pub(in crate::app) fn search_move(&mut self, delta: isize) {
        let total = self.search_row_count();
        if total == 0 {
            self.search.selected = None;
            return;
        }
        let current = self
            .search
            .selected
            .and_then(|(fi, mi)| self.search_row_position(fi, mi))
            .unwrap_or(0);
        let row = current.saturating_add_signed(delta).min(total - 1);
        let page = self.layout.search_list.height.max(1) as usize;
        if row < self.search.scroll {
            self.search.scroll = row;
        } else if row >= self.search.scroll + page {
            self.search.scroll = row + 1 - page;
        }
        if let Some((fi, mi)) = self.search_visible_rows(row, 1).first().copied() {
            self.search.selected = mi.map(|mi| (fi, mi)).or(Some((fi, 0)));
        }
    }

    pub(in crate::app) fn search_hit_valid(&self) -> bool {
        self.search.selected.is_some_and(|(fi, mi)| {
            self.search
                .results
                .files
                .get(fi)
                .is_some_and(|f| mi < f.matches.len())
        })
    }

    pub(in crate::app) fn open_selected_search_hit(&mut self) {
        if !self.search_hit_valid() {
            self.search.selected = self.first_search_hit();
        }
        match self.search.selected {
            Some((fi, mi)) => self.open_search_hit(fi, mi),
            None => self.update_search(),
        }
    }

    /// Jump to a result: open its file and select the occurrence.
    pub fn open_search_hit(&mut self, fi: usize, mi: usize) {
        let Some(f) = self.search.results.files.get(fi) else {
            return;
        };
        let Some(m) = f.matches.get(mi) else {
            return;
        };
        let (path, line, start, end, kind) = (f.path.clone(), m.line, m.start, m.end, m.kind);
        self.search.selected = Some((fi, mi));
        if kind == search::MatchKind::DirectoryName {
            self.explorer.reveal(&path);
            self.explorer.expand();
            self.show_sidebar = true;
            self.toast("Directory revealed in Explorer", ToastKind::Info);
            return;
        }
        self.open_file(&path);
        if kind == search::MatchKind::Content
            && let Some(e) = self.editor_mut()
        {
            let line = line.min(e.doc.len_lines().saturating_sub(1));
            let len = e.doc.line_len(line);
            let s = e.doc.idx(line, start.min(len));
            let en = e.doc.idx(line, end.min(len));
            e.sel = Selection::new(s, en);
            e.center_on_cursor();
            e.scroll_into_view();
        }
        // Keep typing in the search box; Esc goes back to the editor.
        self.focus = Focus::Search;
    }

    pub(in crate::app) fn toggle_search_file(&mut self, fi: usize) {
        let Some(path) = self.search.results.files.get(fi).map(|f| f.path.clone()) else {
            return;
        };
        if !self.search.collapsed.remove(&path) {
            self.search.collapsed.insert(path);
        }
        self.search.rows_version = self.search.rows_version.wrapping_add(1);
    }

    /// Replace in one path: an open editor keeps the change in memory (so it
    /// can be undone and saved); a closed file is written to disk.
    pub(in crate::app) fn replace_in_path(
        &mut self,
        path: &Path,
        re: &Regex,
        replacement: &str,
        literal: bool,
    ) -> Result<usize, ()> {
        if let Some(i) = self
            .editors
            .iter()
            .position(|e| e.doc.path.as_deref() == Some(path))
        {
            if self.editors[i].doc.is_read_only() {
                return Err(());
            }
            let text = self.editors[i].doc.rope.to_string();
            let (new, n) = search::replace_in_text(&text, re, replacement, literal);
            if n > 0 {
                self.editors[i].replace_document(&new);
            }
            return Ok(n);
        }
        let file = search::TextFile::read(path).ok_or(())?;
        let (new, n) = search::replace_in_text(&file.text, re, replacement, literal);
        if n == 0 {
            return Ok(0);
        }
        file.write(&new).map_err(|_| ())?;
        Ok(n)
    }

    pub(in crate::app) fn after_search_replace(&mut self, total: usize, files: usize, failed: usize) {
        if total == 0 {
            let (text, kind) = if failed > 0 {
                (
                    "Could not replace: some files could not be read".to_string(),
                    ToastKind::Error,
                )
            } else {
                ("No matches to replace".to_string(), ToastKind::Info)
            };
            self.toast(text, kind);
            return;
        }
        self.search.key = None;
        self.update_search();
        let mut msg = format!("Replaced {total} occurrence(s) in {files} file(s)");
        if failed > 0 {
            msg.push_str(&format!(" · {failed} failed"));
        }
        self.toast(
            msg,
            if failed > 0 {
                ToastKind::Error
            } else {
                ToastKind::Success
            },
        );
    }

    pub(in crate::app) fn search_replace_all(&mut self) {
        if !self.search_replacement_ready() {
            return;
        }
        let Some(re) = self.search_regex() else {
            return;
        };
        let literal = !self.search.regex;
        let replacement = self.search.replacement.clone();
        let paths: Vec<PathBuf> = self
            .search
            .results
            .files
            .iter()
            .map(|f| f.path.clone())
            .collect();
        let (mut total, mut files, mut failed) = (0, 0, 0);
        for path in paths {
            match self.replace_in_path(&path, &re, &replacement, literal) {
                Ok(0) => {}
                Ok(n) => {
                    total += n;
                    files += 1;
                }
                Err(()) => failed += 1,
            }
        }
        self.after_search_replace(total, files, failed);
    }

    pub(in crate::app) fn search_replace_file(&mut self) {
        if !self.search_replacement_ready() {
            return;
        }
        if !self.search_hit_valid() {
            self.toast("Select a result first", ToastKind::Info);
            return;
        }
        let Some((fi, _)) = self.search.selected else {
            return;
        };
        let Some(path) = self.search.results.files.get(fi).map(|f| f.path.clone()) else {
            return;
        };
        let Some(re) = self.search_regex() else {
            return;
        };
        let literal = !self.search.regex;
        let replacement = self.search.replacement.clone();
        match self.replace_in_path(&path, &re, &replacement, literal) {
            Ok(n) => self.after_search_replace(n, if n > 0 { 1 } else { 0 }, 0),
            Err(()) => self.after_search_replace(0, 0, 1),
        }
    }

    /// Replace just the selected occurrence.
    pub fn search_replace_one(&mut self, fi: usize, mi: usize) {
        if !self.search_replacement_ready() {
            return;
        }
        if !self
            .search
            .results
            .files
            .get(fi)
            .and_then(|f| f.matches.get(mi))
            .is_some_and(|m| m.kind == search::MatchKind::Content)
        {
            self.toast(
                "Name matches are read-only; select a content match to replace",
                ToastKind::Info,
            );
            return;
        }
        let Some(re) = self.search_regex() else {
            return;
        };
        let literal = !self.search.regex;
        let replacement = self.search.replacement.clone();
        let Some((path, line, start)) = self.search.results.files.get(fi).and_then(|f| {
            let m = f.matches.get(mi)?;
            Some((f.path.clone(), m.line, m.start))
        }) else {
            return;
        };
        let mut done = false;
        if let Some(i) = self
            .editors
            .iter()
            .position(|e| e.doc.path.as_deref() == Some(path.as_path()))
        {
            let e = &mut self.editors[i];
            if line < e.doc.len_lines() {
                let text = e.doc.line_str(line);
                if let Some(new_line) = search::replace_at(&text, start, &re, &replacement, literal)
                {
                    let s = e.doc.line_start(line);
                    let len = e.doc.line_len(line);
                    e.replace_range(s, s + len, &new_line);
                    done = true;
                }
            }
        } else if let Some(file) = search::TextFile::read(&path) {
            let mut out = String::with_capacity(file.text.len());
            for (n, l) in file.text.split('\n').enumerate() {
                if n > 0 {
                    out.push('\n');
                }
                if n == line && !done {
                    match search::replace_at(l, start, &re, &replacement, literal) {
                        Some(new_line) => {
                            out.push_str(&new_line);
                            done = true;
                        }
                        None => out.push_str(l),
                    }
                } else {
                    out.push_str(l);
                }
            }
            if done && file.write(&out).is_err() {
                done = false;
            }
        }
        if done {
            self.search.key = None;
            self.update_search();
            self.toast("Replaced 1 occurrence", ToastKind::Success);
        } else {
            self.toast("That match is gone — search again", ToastKind::Info);
        }
    }

    pub(in crate::app) fn search_replace_one_selected(&mut self) {
        if !self.search_hit_valid() {
            self.toast("Select a result first", ToastKind::Info);
            return;
        }
        if let Some((fi, mi)) = self.search.selected {
            self.search_replace_one(fi, mi);
        }
    }

    pub(in crate::app) fn search_button(&mut self, b: u8) {
        match b {
            0 => self.search.case_sensitive = !self.search.case_sensitive,
            1 => self.search.whole_word = !self.search.whole_word,
            2 => self.search.regex = !self.search.regex,
            3 => {
                self.search_replace_all();
                return;
            }
            4 => {
                self.search_replace_file();
                return;
            }
            5 => {
                self.close_search();
                return;
            }
            6 => self.search.options.content = !self.search.options.content,
            7 => self.search.options.file_names = !self.search.options.file_names,
            8 => self.search.options.directory_names = !self.search.options.directory_names,
            9 => {
                self.search.options.ignore_binary = !self.search.options.ignore_binary;
                self.persist_search_preferences();
            }
            10 => {
                if self.search_running() {
                    self.cancel_search();
                } else {
                    self.refresh_search();
                }
                return;
            }
            11 => {
                self.toggle_replace_search();
                return;
            }
            _ => return,
        }
        self.update_search();
    }

    pub(in crate::app) fn cycle_search_field(&mut self, back: bool) {
        let mut fields = vec![
            SearchField::Query,
            SearchField::Root,
            SearchField::Dirs,
            SearchField::Filter,
            SearchField::Limit,
        ];
        if self.search.replace {
            fields.insert(1, SearchField::Replace);
        }
        let i = fields
            .iter()
            .position(|f| *f == self.search.field)
            .unwrap_or(0);
        let n = fields.len();
        if self.search.field == SearchField::Limit && !self.search.limit_error {
            self.persist_search_preferences();
        }
        self.search.field = fields[if back { (i + n - 1) % n } else { (i + 1) % n }];
    }

    pub(in crate::app) fn search_key(&mut self, code: KeyCode, ctrl: bool, shift: bool, alt: bool) {
        match (code, ctrl, shift, alt) {
            (KeyCode::Esc, ..) => {
                self.close_search();
            }
            (KeyCode::Tab, ..) | (KeyCode::BackTab, ..) => {
                self.cycle_search_field(code == KeyCode::BackTab || shift);
            }
            (KeyCode::Enter, true, true, _) => {
                if self.search.replace {
                    self.search_replace_one_selected();
                }
            }
            (KeyCode::Enter, true, false, _) => {
                if self.search.replace {
                    self.search_replace_all();
                } else {
                    self.open_selected_search_hit();
                }
            }
            (KeyCode::Enter, false, false, true) => {
                if self.search.replace {
                    self.search_replace_file();
                }
            }
            (KeyCode::Enter, false, false, false) => {
                if self.search.field == SearchField::Limit {
                    self.update_search();
                    if !self.search.limit_error {
                        self.persist_search_preferences();
                    }
                    return;
                }
                if self.search.replace && self.search.field == SearchField::Replace {
                    self.search_replace_one_selected();
                } else {
                    self.open_selected_search_hit();
                }
            }
            (KeyCode::F(5), ..) => {
                self.refresh_search();
            }
            (KeyCode::Char('1'), _, _, true) => {
                self.search_button(6);
            }
            (KeyCode::Char('2'), _, _, true) => {
                self.search_button(7);
            }
            (KeyCode::Char('3'), _, _, true) => {
                self.search_button(8);
            }
            (KeyCode::Char('b'), _, _, true) => {
                self.search_button(9);
            }
            (KeyCode::Char('l'), _, _, true) => {
                self.search.field = SearchField::Limit;
            }
            (KeyCode::Up, ..) => {
                self.search_move(-1);
            }
            (KeyCode::Down, ..) => {
                self.search_move(1);
            }
            (KeyCode::PageUp, ..) => {
                self.search_move(-10);
            }
            (KeyCode::PageDown, ..) => {
                self.search_move(10);
            }
            (KeyCode::Char('c'), _, _, true) => {
                self.search.case_sensitive = !self.search.case_sensitive;
                self.update_search();
            }
            (KeyCode::Char('w'), _, _, true) => {
                self.search.whole_word = !self.search.whole_word;
                self.update_search();
            }
            (KeyCode::Char('r'), _, _, true) => {
                self.search.regex = !self.search.regex;
                self.update_search();
            }
            _ => {
                // Field editing.
                let selected = self.search.field == SearchField::Query
                    && std::mem::take(&mut self.search.query_selected);
                if selected
                    && matches!(
                        code,
                        KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete
                    )
                {
                    self.search.query.clear();
                    self.search.query_cursor = 0;
                    if !matches!(code, KeyCode::Char(_)) {
                        self.update_search();
                        return;
                    }
                }
                let (field, cur) = self.search_field_mut();
                match code {
                    KeyCode::Left => *cur = cur.saturating_sub(1),
                    KeyCode::Right => *cur = (*cur + 1).min(field.chars().count()),
                    KeyCode::Home => *cur = 0,
                    KeyCode::End => *cur = field.chars().count(),
                    KeyCode::Backspace if ctrl => {
                        field.clear();
                        *cur = 0;
                    }
                    KeyCode::Backspace => {
                        if *cur > 0 {
                            let b = byte_at(field, *cur - 1);
                            field.remove(b);
                            *cur -= 1;
                        }
                    }
                    KeyCode::Delete => {
                        if *cur < field.chars().count() {
                            let b = byte_at(field, *cur);
                            field.remove(b);
                        }
                    }
                    KeyCode::Char(c) if !ctrl && !alt => {
                        let b = byte_at(field, *cur);
                        field.insert(b, c);
                        *cur += 1;
                    }
                    _ => return,
                }
                self.update_search();
            }
        }
    }

    pub(in crate::app) fn search_scroll_to(&mut self, y: u16) {
        let track = self.layout.search_scrollbar;
        let rows = self.search_row_count();
        let page = self.layout.search_list.height as usize;
        let max = rows.saturating_sub(page);
        let at = y.saturating_sub(track.y) as usize;
        self.search.scroll = (at * max / track.height.max(1) as usize).min(max);
    }
}
