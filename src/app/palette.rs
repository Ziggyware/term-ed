//! App methods: palette (split from app.rs by cohesion).

use super::*;

impl App {
    /// Enter in a PaletteMode::List palette (UE round 14).
    pub(in crate::app) fn list_accept(&mut self, index: usize) {
        let Some((label, _, payload)) = self.list_rows.get(index).cloned() else {
            return;
        };
        match self.list_kind {
            ListKind::Info | ListKind::Perf => {}
            ListKind::Scm => {
                if payload.is_empty() {
                    return;
                }
                let root = self.explorer.root.clone();
                let staged = crate::core::scm::status(&root)
                    .map(|st| {
                        st.entries
                            .iter()
                            .find(|e| e.path == payload)
                            .is_some_and(|e| e.staged() && !e.unstaged())
                    })
                    .unwrap_or(false);
                let result = if staged {
                    crate::core::scm::unstage(&root, std::slice::from_ref(&payload))
                } else {
                    crate::core::scm::stage(&root, std::slice::from_ref(&payload))
                };
                match result {
                    Ok(()) => {
                        self.toast(
                            format!("{} {payload}", if staged { "Unstaged" } else { "Staged" }),
                            ToastKind::Success,
                        );
                        self.scm_status_list();
                    }
                    Err(e) => self.toast(e, ToastKind::Error),
                }
            }
            ListKind::Branches => {
                if payload.is_empty() {
                    return;
                }
                let root = self.explorer.root.clone();
                match crate::core::scm::switch_branch(&root, &payload) {
                    Ok(_) => {
                        self.git_branch = Some(payload.clone());
                        self.explorer.refresh();
                        self.toast(format!("On branch {payload}"), ToastKind::Success);
                    }
                    Err(e) => self.toast(e, ToastKind::Error),
                }
            }
            ListKind::Stash | ListKind::History => {
                let text = if payload.is_empty() { label } else { payload };
                self.clipboard.set(text.clone(), false);
                self.toast(format!("Copied {text}"), ToastKind::Info);
            }
            ListKind::Macros => {
                let steps = self
                    .macro_store
                    .get(&payload)
                    .map(|m| m.steps.clone())
                    .unwrap_or_default();
                self.play_macro(&steps);
            }
            ListKind::MacroDelete => {
                if self.macro_store.delete(&payload) {
                    let path = crate::config::config_dir().join("macros.txt");
                    match self.macro_store.save(&path) {
                        Ok(()) => self.toast(format!("Macro `{payload}` deleted"), ToastKind::Info),
                        Err(e) => self.toast(
                            format!("Macro deleted in memory but save failed: {e}"),
                            ToastKind::Error,
                        ),
                    }
                }
            }
            ListKind::Keybindings => {
                if let Some(entry) = crate::core::registry::by_id(&payload) {
                    self.run(entry.cmd);
                }
            }
            ListKind::Symbols | ListKind::Breakpoints => {
                let mut parts = payload.splitn(2, '\t');
                let (Some(rel), Some(line)) = (parts.next(), parts.next()) else {
                    return;
                };
                let line: usize = line.parse().unwrap_or(0);
                let path = self.explorer.root.join(rel);
                self.record_nav();
                self.open_file(&path);
                if let Some(e) = self.editor_mut() {
                    e.goto_line(line);
                    e.scroll_into_view();
                }
                self.focus = Focus::Editor;
            }
            ListKind::Tests => {
                if let Ok(i) = payload.parse::<usize>() {
                    let argv = self
                        .test_cases
                        .get(i)
                        .map(crate::core::test_explorer::run_argv);
                    if let Some(argv) = argv {
                        self.run_argv_in_terminal(&argv);
                    }
                }
            }
            ListKind::Launch => {
                // Copy the DAP payload (initialize + setBreakpoints for the
                // current file) and run the program in the terminal. A live
                // debug-adapter session is the next slice (ledger).
                let rel = self.rel_current_file().unwrap_or_default();
                let bps: Vec<&crate::core::debug::Breakpoint> = self.breakpoints.for_file(&rel);
                let dap = format!(
                    "{}\n{}",
                    crate::core::debug::initialize_request(1),
                    crate::core::debug::set_breakpoints_request(2, &rel, &bps)
                );
                self.clipboard.set(dap, false);
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&payload) {
                    let mut argv = vec![v["program"].as_str().unwrap_or_default().to_string()];
                    if let Some(args) = v["args"].as_array() {
                        argv.extend(args.iter().filter_map(|a| a.as_str().map(str::to_string)));
                    }
                    argv.retain(|a| !a.is_empty());
                    self.run_argv_in_terminal(&argv);
                }
                self.toast(
                    "DAP payload copied; program running in terminal",
                    ToastKind::Info,
                );
            }
            ListKind::DataColumns => {
                if let Ok(col) = payload.parse::<usize>()
                    && let Some(table) = &mut self.data_table
                {
                    table.sort_by(col, false);
                }
                // Re-show the sorted table without reloading from disk.
                let Some(table) = &self.data_table else {
                    return;
                };
                let mut rows = vec![(
                    format!("▦ {} (sorted)", self.data_table_source),
                    String::new(),
                    String::new(),
                )];
                for line in table.render(200).lines() {
                    rows.push((line.to_string(), String::new(), String::new()));
                }
                self.open_list(ListKind::Info, rows);
            }
            // ---- UE round 15 list kinds ----
            ListKind::LaunchLive => {
                if let Ok(i) = payload.parse::<usize>() {
                    self.debug_start_config(i);
                }
            }
            ListKind::DebugStack => {
                let mut parts = payload.splitn(3, '\t');
                let (Some(rel), Some(line), Some(frame)) =
                    (parts.next(), parts.next(), parts.next())
                else {
                    return;
                };
                if !rel.is_empty() {
                    let path = if Path::new(rel).is_absolute() {
                        PathBuf::from(rel)
                    } else {
                        self.explorer.root.join(rel)
                    };
                    self.open_file(&path);
                    if let Some(e) = self.editor_mut() {
                        e.goto_line(line.parse().unwrap_or(0));
                        e.scroll_into_view();
                    }
                    self.focus = Focus::Editor;
                }
                if let Ok(frame_id) = frame.parse::<i64>()
                    && let Some(session) = &mut self.dap_session
                {
                    let _ = session.request_variables(frame_id);
                }
            }
            ListKind::DebugVars => {
                if let Some((_, reference)) = payload.rsplit_once('\t')
                    && let Ok(reference) = reference.parse::<i64>()
                    && reference > 0
                    && let Some(session) = &mut self.dap_session
                {
                    let _ = session.request_variable_children(reference);
                    self.toast("Expanding variable — reopen Variables", ToastKind::Info);
                }
            }
            ListKind::Hunks => {
                if payload.is_empty() {
                    return;
                }
                let mut parts = payload.splitn(3, '\t');
                let (Some(staged), Some(rel), Some(index)) =
                    (parts.next(), parts.next(), parts.next())
                else {
                    return;
                };
                let staged = staged == "1";
                let index: usize = index.parse().unwrap_or(0);
                let root = self.explorer.root.clone();
                let rel = rel.to_string();
                match crate::core::diff_hunks::file_diff(&root, &rel, staged) {
                    Ok(fd) => {
                        let result = if staged {
                            crate::core::diff_hunks::unstage_hunk(&root, &fd, index)
                        } else {
                            crate::core::diff_hunks::stage_hunk(&root, &fd, index)
                        };
                        match result {
                            Ok(()) => {
                                self.toast(
                                    format!(
                                        "Hunk {} {}",
                                        index + 1,
                                        if staged { "unstaged" } else { "staged" }
                                    ),
                                    ToastKind::Success,
                                );
                                self.scm_diff_hunks();
                            }
                            Err(e) => self.toast(e, ToastKind::Error),
                        }
                    }
                    Err(e) => self.toast(e, ToastKind::Error),
                }
            }
            ListKind::Conflicts => {
                if let Some((rel, index)) = payload.rsplit_once('\t') {
                    let index: usize = index.parse().unwrap_or(0);
                    self.conflict_resolution_list(rel, index);
                }
            }
            ListKind::ConflictResolve => {
                let Some((rel, index)) = self.conflict_target.clone() else {
                    return;
                };
                let resolution = match payload.as_str() {
                    "ours" => crate::core::diff_hunks::Resolution::Ours,
                    "theirs" => crate::core::diff_hunks::Resolution::Theirs,
                    "both" => crate::core::diff_hunks::Resolution::Both,
                    "base" => crate::core::diff_hunks::Resolution::Base,
                    _ => return,
                };
                let full = self.explorer.root.join(&rel);
                match std::fs::read_to_string(&full) {
                    Ok(text) => {
                        match crate::core::diff_hunks::resolve_conflict(&text, index, resolution) {
                            Ok(updated) => match std::fs::write(&full, updated) {
                                Ok(()) => {
                                    self.toast(
                                        format!("Conflict in {rel} resolved ({payload})"),
                                        ToastKind::Success,
                                    );
                                    self.open_file(&full);
                                    self.scm_conflicts();
                                }
                                Err(e) => {
                                    self.toast(format!("Cannot write {rel}: {e}"), ToastKind::Error)
                                }
                            },
                            Err(e) => self.toast(e, ToastKind::Error),
                        }
                    }
                    Err(e) => self.toast(format!("Cannot read {rel}: {e}"), ToastKind::Error),
                }
            }
            ListKind::References | ListKind::Problems => {
                let mut parts = payload.splitn(2, '\t');
                let (Some(rel), Some(line)) = (parts.next(), parts.next()) else {
                    return;
                };
                let path = if Path::new(rel).is_absolute() {
                    PathBuf::from(rel)
                } else {
                    self.explorer.root.join(rel)
                };
                self.record_nav();
                self.open_file(&path);
                if let Some(e) = self.editor_mut() {
                    e.goto_line(line.parse().unwrap_or(0));
                    e.scroll_into_view();
                }
                self.focus = Focus::Editor;
            }
            ListKind::RenamePlan => {
                if payload != "apply" {
                    return;
                }
                let Some((old, new, plans)) = self.rename_plan.take() else {
                    return;
                };
                let root = self.explorer.root.clone();
                let (files, replaced, errors) =
                    crate::core::workspace_index::apply_rename_plan(&root, &plans, &old, &new);
                if errors.is_empty() {
                    self.toast(
                        format!(
                            "Renamed {old} → {new}: {replaced} occurrence(s) in {files} file(s)"
                        ),
                        ToastKind::Success,
                    );
                } else {
                    self.toast(
                        format!("Renamed in {files} file(s); errors: {}", errors.join("; ")),
                        ToastKind::Error,
                    );
                }
                self.index_refresh();
            }
            ListKind::TestStatus => {
                if let Some(r) = self.test_results.iter().find(|r| r.name == payload)
                    && !r.detail.is_empty()
                {
                    self.clipboard.set(r.detail.clone(), false);
                    self.toast("Failure detail copied", ToastKind::Info);
                }
            }
            ListKind::Tasks => {
                if !payload.is_empty() {
                    self.run_task_label(&payload);
                }
            }
            ListKind::HttpRequests => {
                if let Ok(i) = payload.parse::<usize>() {
                    self.http_execute(i);
                }
            }
            ListKind::HttpCurl => {
                if let Ok(i) = payload.parse::<usize>()
                    && let Some(req) = self.http_cache.get(i)
                {
                    let curl = crate::core::http_client::curl_command(req);
                    self.clipboard.set(curl, false);
                    self.toast("curl command copied", ToastKind::Success);
                }
            }
            ListKind::DataExport => {
                let Some(table) = &self.data_table else {
                    return;
                };
                let text = match payload.as_str() {
                    "csv" => crate::core::table_query::export_csv(table),
                    "tsv" => crate::core::table_query::export_tsv(table),
                    "json" => crate::core::table_query::export_json(table),
                    "markdown" => crate::core::table_query::export_markdown(table),
                    "html" => crate::core::table_query::export_html(table),
                    _ => return,
                };
                self.clipboard.set(text, false);
                self.toast(
                    format!("Table exported as {} (copied)", payload.to_uppercase()),
                    ToastKind::Success,
                );
            }
            ListKind::MacroEdit => {
                if !payload.is_empty() {
                    self.macro_steps_list(&payload);
                }
            }
            ListKind::MacroSteps => {
                let (Some(name), Ok(index)) =
                    (self.macro_edit_name.clone(), payload.parse::<usize>())
                else {
                    return;
                };
                let removed = self
                    .macro_store
                    .macros
                    .iter_mut()
                    .find(|m| m.name == name)
                    .and_then(|m| m.remove_step(index));
                if let Some(step) = removed {
                    let path = crate::config::config_dir().join("macros.txt");
                    match self.macro_store.save(&path) {
                        Ok(()) => self.toast(format!("Removed step `{step}`"), ToastKind::Info),
                        Err(e) => self.toast(
                            format!("Step removed in memory but save failed: {e}"),
                            ToastKind::Error,
                        ),
                    }
                    self.macro_steps_list(&name);
                }
            }
            ListKind::MacroExport => {
                if let Some(json) = self.macro_store.export_json(&payload) {
                    self.clipboard.set(json, false);
                    self.toast(format!("Macro `{payload}` JSON copied"), ToastKind::Success);
                }
            }
            ListKind::ThemeFix => {
                if !payload.is_empty() {
                    self.clipboard.set(payload.clone(), false);
                    self.toast(format!("Copied {payload}"), ToastKind::Info);
                }
            }
            ListKind::ThemeCss => {
                if !payload.is_empty() {
                    self.clipboard.set(payload, false);
                    self.toast("CSS variables copied", ToastKind::Success);
                }
            }
            ListKind::Transform => {
                if !payload.is_empty() {
                    self.transform_apply(&payload);
                }
            }
            ListKind::Notebook => {
                // UE-333: Enter runs a code cell in the kernel;
                // markdown/raw cells copy their source.
                if let Ok(i) = payload.parse::<usize>() {
                    self.notebook_run_cell(i);
                }
            }
            ListKind::NotebookExport => {
                if let Some(nb) = self.current_notebook() {
                    let text = match payload.as_str() {
                        "script" => nb.to_python_script(),
                        "markdown" => nb.to_markdown(),
                        "json" => nb.to_json_string(),
                        _ => return,
                    };
                    self.clipboard.set(text, false);
                    self.toast("Notebook export copied", ToastKind::Success);
                }
            }
            ListKind::Coverage => {
                if let Ok(line) = payload.parse::<u32>() {
                    if let Some(e) = self.editor_mut() {
                        e.goto_line(line.saturating_sub(1) as usize);
                        e.scroll_into_view();
                    }
                    self.focus = Focus::Editor;
                } else if !payload.is_empty() {
                    let path = self.explorer.root.join(&payload);
                    self.open_file(&path);
                    self.focus = Focus::Editor;
                }
            }
            ListKind::Extensions => {
                if !payload.is_empty() {
                    let enabled = self
                        .extension_registry
                        .get(&payload)
                        .map(|e| e.enabled)
                        .unwrap_or(false);
                    let _ = self.extension_registry.set_enabled(&payload, !enabled);
                    self.extensions_list();
                }
            }
            ListKind::ExtensionCommands => {
                if let Some((ext_id, cmd_id)) = payload.split_once('\t') {
                    let vars = crate::core::extensions::PlanVariables {
                        file: self
                            .editor()
                            .and_then(|e| e.doc.path.as_ref())
                            .map(|p| p.display().to_string()),
                        workspace: Some(self.explorer.root.display().to_string()),
                        line: self.editor().map(|e| e.cursor().0 as u64 + 1),
                        column: self.editor().map(|e| e.cursor().1 as u64 + 1),
                        language: None,
                    };
                    match crate::core::extensions::plan_command(
                        &self.extension_registry,
                        ext_id,
                        cmd_id,
                        &vars,
                    ) {
                        Ok(plan) => self.run_argv_in_terminal(&plan.argv),
                        Err(e) => self.toast(e.to_string(), ToastKind::Error),
                    }
                }
            }
            ListKind::Remote => {
                if !payload.is_empty() {
                    self.remote_browse = Some((payload.clone(), "~".to_string()));
                    self.remote_connect_target(&payload);
                }
            }
            ListKind::RemoteBrowse => {
                if let Some((host, _)) = self.remote_browse.clone()
                    && !payload.is_empty()
                {
                    if payload.ends_with('/') {
                        self.remote_browse =
                            Some((host, payload.trim_end_matches('/').to_string()));
                        self.remote_browse_fetch();
                    } else {
                        self.remote_open_file(&host, &payload);
                    }
                }
            }
            ListKind::AgentRoster | ListKind::AgentTrace | ListKind::TaskOutput => {
                if !payload.is_empty() {
                    self.clipboard.set(payload.clone(), false);
                    self.toast("Copied", ToastKind::Info);
                }
            }
            ListKind::AgentContracts => {
                // Enter approves a proposed contract (UE-355).
                let outcome = self
                    .agent_contracts
                    .iter_mut()
                    .find(|c| c.id == payload)
                    .map(|contract| {
                        let id = contract.id.clone();
                        contract.approve().map(|()| id)
                    });
                match outcome {
                    Some(Ok(id)) => {
                        self.toast(format!("Contract {id} approved"), ToastKind::Success)
                    }
                    Some(Err(e)) => self.toast(e.to_string(), ToastKind::Error),
                    None => {}
                }
            }
            ListKind::McpServers => {
                // Enter toggles a server, or a tool when payload is namespaced.
                if payload.contains("__") {
                    self.mcp_hub_view.toggle_tool(&payload);
                    self.toast(format!("Toggled tool {payload}"), ToastKind::Info);
                } else if !payload.is_empty() {
                    self.mcp_hub_view.toggle_server(&payload);
                    self.toast(format!("Toggled server {payload}"), ToastKind::Info);
                }
                self.mcp_hub_list();
            }
            ListKind::McpPrompts => {
                if !payload.is_empty() {
                    self.agent.input = format!("/{payload} ");
                    self.toast(
                        "MCP prompt staged in agent input — add arguments and send",
                        ToastKind::Info,
                    );
                }
            }
            ListKind::McpResources => {
                if !payload.is_empty() {
                    self.clipboard.set(payload.clone(), false);
                    self.toast(format!("Copied {payload}"), ToastKind::Info);
                }
            }
            ListKind::AiResearch | ListKind::AgentMemory | ListKind::McpInventory => {
                if !payload.is_empty() {
                    self.clipboard.set(payload.clone(), false);
                    self.toast("Copied", ToastKind::Info);
                }
            }
            ListKind::McpAuthority => {
                // Enter runs the deterministic gate at a Write ceiling
                // without policy approval: Execute/Delegate/Payment
                // tools deny and the decision is logged (RP-06).
                if payload.contains("__") {
                    match self.authority_lattice.authorize(
                        &payload,
                        crate::core::research::Authority::Write,
                        false,
                    ) {
                        Ok(()) => self.toast(
                            format!("{payload}: allowed at Write ceiling"),
                            ToastKind::Success,
                        ),
                        Err(e) => self.toast(e, ToastKind::Error),
                    }
                    self.mcp_authority_list();
                }
            }
            ListKind::AgentTransactions => {
                if !payload.is_empty() {
                    let outcome = self.edit_ledger_store().approve(&payload, now_ms());
                    match outcome {
                        Ok(()) => {
                            let path = self.explorer.root.join(".term-ed/edit-transactions.json");
                            match self.edit_ledger_store().save(&path) {
                                Ok(()) => self.toast(
                                    format!("Transaction {payload} approved"),
                                    ToastKind::Success,
                                ),
                                Err(e) => self.toast(
                                    format!("Approved but save failed: {e}"),
                                    ToastKind::Error,
                                ),
                            }
                        }
                        Err(e) => self.toast(e, ToastKind::Error),
                    }
                    self.agent_transactions_list();
                }
            }
            ListKind::McpTestCall => {
                if payload.contains("__") {
                    let verdict = self.authority_lattice.authorize(
                        &payload,
                        crate::core::research::Authority::Write,
                        false,
                    );
                    self.agent.input = format!(
                        "Call MCP tool {payload} with arguments I provide next; \
                         show the exact arguments and wait for my approval before executing."
                    );
                    self.agent.cursor = self.agent.input.chars().count();
                    match verdict {
                        Ok(()) => self.toast(
                            format!("{payload} staged — allowed at Write ceiling"),
                            ToastKind::Info,
                        ),
                        Err(e) => {
                            self.toast(format!("{payload} staged; gate: {e}"), ToastKind::Info)
                        }
                    }
                }
            }
            ListKind::DebugPanel | ListKind::DataGrid => {}
            ListKind::Collab => {}
            ListKind::HttpEnv => {
                if !payload.is_empty() {
                    self.http_env_name = payload.clone();
                    self.toast(format!("HTTP environment: {payload}"), ToastKind::Success);
                }
            }
            ListKind::HttpHistory => {
                if let Ok(i) = payload.parse::<usize>()
                    && let Some(resp) = self.http_history.get_from_newest(i)
                {
                    self.clipboard.set(resp.render(), false);
                    self.toast("Response copied", ToastKind::Success);
                }
            }
            ListKind::Watch => {
                if payload == "add" {
                    self.prompt_edit(
                        "Add Watch Expression",
                        "e.g. items.len() — assignments are rejected",
                        "",
                        crate::management::EditTarget::DebugWatchAdd,
                    );
                } else if let Ok(id) = payload.parse::<u64>() {
                    self.debug_console.watches.remove(id);
                    self.debug_watch_list();
                }
            }
            ListKind::Profiles => {
                if !payload.is_empty() {
                    self.profile_apply(&payload);
                }
            }
        }
    }

    /// Open the editor context menu for the word under the caret. The menu is
    /// the normal palette, so filtering by typing works and every action also
    /// appears in the command list.
    pub fn open_context_menu(&mut self) {
        let word = self.symbol_under_caret();
        let (context, word_label) = match &word {
            Some(w) => (
                format!(
                    "`{}` ({}), line {}",
                    w.text,
                    w.kind.label(),
                    self.editor().map(|e| e.cursor().0 + 1).unwrap_or(0)
                ),
                w.text.clone(),
            ),
            None => (
                "no symbol here; cursor actions only".to_string(),
                String::new(),
            ),
        };
        self.management.word = word;
        let mut items: Vec<String> = Vec::new();
        let mut hints: Vec<String> = Vec::new();
        let mut runnable: Vec<Command> = Vec::new();
        fn push(
            title: String,
            hint: &str,
            cmd: Command,
            items: &mut Vec<String>,
            hints: &mut Vec<String>,
            run: &mut Vec<Command>,
        ) {
            items.push(title);
            hints.push(hint.to_string());
            run.push(cmd);
        }
        if !word_label.is_empty() {
            push(
                format!("Inspect {word_label}"),
                "Declaration, uses and likely problems",
                Command::InspectSymbol,
                &mut items,
                &mut hints,
                &mut runnable,
            );
            push(
                format!("Go to Definition of {word_label}"),
                "Nearest declaration in this file",
                Command::GotoDefinition,
                &mut items,
                &mut hints,
                &mut runnable,
            );
            push(
                format!("Find All References to {word_label}"),
                "Whole project, whole word",
                Command::FindReferences,
                &mut items,
                &mut hints,
                &mut runnable,
            );
            push(
                format!("Rename {word_label}..."),
                "Preview before anything changes",
                Command::RenameSymbol,
                &mut items,
                &mut hints,
                &mut runnable,
            );
            push(
                format!("Copy File:Line of {word_label}"),
                "For sharing and notes",
                Command::CopySymbolPath,
                &mut items,
                &mut hints,
                &mut runnable,
            );
        }
        for (title, hint, cmd) in [
            (
                "Extract Enclosing Block...",
                "Pull a function into its own buffer",
                Command::ExtractBlock,
            ),
            (
                "Sort Selected Lines",
                "Case-insensitive, keeps duplicates",
                Command::SortLines,
            ),
            (
                "Remove Duplicate Lines",
                "Keeps the first of each",
                Command::DedupeLines,
            ),
            ("Find in Files", "Search the project", Command::FindInFiles),
            (
                "Toggle Line Comment",
                "Comment the selection",
                Command::ToggleComment,
            ),
        ] {
            push(
                title.to_string(),
                hint,
                cmd,
                &mut items,
                &mut hints,
                &mut runnable,
            );
        }
        // UE-205: invented AI section, generated from this exact context
        // (symbol/selection/diagnostics/git) at menu-open time.
        let ai_entries = self.invented_ai_entries(crate::core::ai_menu::MenuOrigin::Editor);
        let mut ai_rows: Vec<Option<usize>> = vec![None; items.len()];
        for (i, entry) in ai_entries.iter().enumerate() {
            items.push(entry.title.clone());
            hints.push(entry.hint());
            ai_rows.push(Some(i));
        }
        self.management.context_commands = runnable;
        self.palette = Some(Palette {
            mode: PaletteMode::ContextMenu,
            filtered: (0..items.len())
                .map(|index| crate::fuzzy::Scored {
                    index,
                    score: 0,
                    positions: Vec::new(),
                })
                .collect(),
            items,
            hints,
            ai_entries,
            ai_rows,
            ..Palette::default()
        });
        // Remember the subject so the palette title can name it.
        self.management.context_title = context;
        self.focus = Focus::Palette;
        // UE-205/228: heuristic rows are already rendered; stream model
        // enrichment into this open menu in the background.
        self.start_menu_enrichment(crate::core::ai_menu::MenuOrigin::Editor);
    }

    /// UE-218: a palette of only the invented entries for this context.
    pub(in crate::app) fn open_ai_menu(&mut self) {
        self.open_ai_menu_origin(crate::core::ai_menu::MenuOrigin::Editor);
    }

    /// UE-221..224: invented-actions palette for a specific menu origin
    /// (terminal / problems / git / agent), same palette both surfaces.
    pub(in crate::app) fn open_ai_menu_origin(&mut self, origin: crate::core::ai_menu::MenuOrigin) {
        let entries = self.invented_ai_entries(origin);
        if entries.is_empty() {
            self.toast(
                if self.preferences.editor.ai_menus {
                    "No invented AI actions for this file"
                } else {
                    "Invented AI menus are off (AI: Toggle Invented AI Menu Entries)"
                },
                ToastKind::Info,
            );
            return;
        }
        let items: Vec<String> = entries.iter().map(|e| e.title.clone()).collect();
        let hints: Vec<String> = entries.iter().map(|e| e.hint()).collect();
        let ai_rows: Vec<Option<usize>> = (0..entries.len()).map(Some).collect();
        self.palette = Some(Palette {
            mode: PaletteMode::AiMenu,
            filtered: (0..items.len())
                .map(|index| crate::fuzzy::Scored {
                    index,
                    score: 0,
                    positions: Vec::new(),
                })
                .collect(),
            items,
            hints,
            ai_entries: entries,
            ai_rows,
            ..Palette::default()
        });
        self.focus = Focus::Palette;
        // UE-223/228: same live enrichment for origin menus (git,
        // terminal, problems, agent) — merged under cap/dedupe.
        self.start_menu_enrichment(origin);
    }

    /// UE-207: settings toggle for invented AI menus, persisted.
    pub(in crate::app) fn toggle_ai_menus(&mut self) {
        self.preferences.editor.ai_menus = !self.preferences.editor.ai_menus;
        if !self.preferences.editor.ai_menus {
            self.close_menu_enrichment();
        }
        let on = self.preferences.editor.ai_menus;
        let prefs = self.preferences.clone();
        match self.save_preferences(prefs) {
            Ok(()) => self.toast(
                format!("Invented AI menu entries {}", if on { "on" } else { "off" }),
                ToastKind::Info,
            ),
            Err(e) => self.toast(
                format!(
                    "Invented AI menu entries {} (not saved: {e:#})",
                    if on { "on" } else { "off" }
                ),
                ToastKind::Error,
            ),
        }
    }

    /// UE-208: cycle the per-menu invented-entry cap, persisted.
    pub(in crate::app) fn cycle_ai_menu_cap(&mut self) {
        let caps = [4u16, 8, 12, 16, 24];
        let cur = self.preferences.editor.ai_menu_cap;
        let next = caps.iter().copied().find(|&c| c > cur).unwrap_or(caps[0]);
        self.preferences.editor.ai_menu_cap = next;
        let prefs = self.preferences.clone();
        match self.save_preferences(prefs) {
            Ok(()) => self.toast(
                format!("Invented AI menu cap: {next} entries per menu"),
                ToastKind::Info,
            ),
            Err(e) => self.toast(
                format!("Invented AI menu cap {next} (not saved: {e:#})"),
                ToastKind::Error,
            ),
        }
    }

    pub(in crate::app) fn dialog_key(&mut self, code: KeyCode) {
        let Some(d) = &mut self.dialog else { return };
        let choice = match code {
            KeyCode::Left | KeyCode::BackTab => {
                d.selected = (d.selected + 2) % 3;
                None
            }
            KeyCode::Right | KeyCode::Tab => {
                d.selected = (d.selected + 1) % 3;
                None
            }
            KeyCode::Enter => Some(d.selected),
            KeyCode::Char('s') | KeyCode::Char('y') => Some(0),
            KeyCode::Char('d') | KeyCode::Char('n') => Some(1),
            KeyCode::Esc | KeyCode::Char('c') => Some(2),
            _ => None,
        };
        if let Some(c) = choice {
            self.dialog_choose(c);
        }
    }

    pub(in crate::app) fn dialog_choose(&mut self, choice: usize) {
        let Some(d) = self.dialog.take() else { return };
        // UE-237: delete dialog — only the first button deletes.
        if let PendingClose::DeleteExplorer(path) = &d.action {
            if choice == 0 {
                let path = path.clone();
                self.explorer_delete_confirmed(&path);
            }
            return;
        }
        let targets: Vec<usize> = match &d.action {
            PendingClose::Tab(i) => vec![*i],
            PendingClose::Quit => (0..self.editors.len()).collect(),
            PendingClose::DeleteExplorer(_) => Vec::new(),
        };
        match choice {
            0 => {
                for i in targets {
                    let e = &mut self.editors[i];
                    if e.doc.is_dirty() {
                        if e.doc.path.is_none() {
                            self.active = i;
                            self.open_palette(PaletteMode::SaveAs);
                            return;
                        }
                        if let Err(err) = e.doc.save() {
                            self.toast(format!("Save failed: {err:#}"), ToastKind::Error);
                            return;
                        }
                    }
                }
                self.do_close(d.action);
            }
            1 => self.do_close(d.action),
            _ => {}
        }
    }

    // ================================================================ palette

    pub fn open_palette(&mut self, mode: PaletteMode) {
        let mut plugin_cmds: Vec<(usize, usize)> = Vec::new();
        let mut cmd_order: Vec<usize> = Vec::new();
        let mut ai_entries: Vec<crate::core::ai_menu::InventedEntry> = Vec::new();
        let mut ai_rows: Vec<Option<usize>> = Vec::new();
        let mut rows_meta: Vec<crate::core::palette_info::RowMeta> = Vec::new();
        let (items, hints): (Vec<String>, Vec<String>) = match mode {
            PaletteMode::Commands => {
                // Frecency (UE-14): most-used commands first; ties keep
                // registry order. cmd_order maps item -> COMMANDS index
                // (or COMMANDS.len() + plugin index) for palette_accept.
                let mut order: Vec<usize> = (0..COMMANDS.len()).collect();
                order.sort_by_key(|&i| {
                    std::cmp::Reverse(
                        self.command_usage
                            .get(crate::core::registry::command_id(COMMANDS[i].cmd))
                            .copied()
                            .unwrap_or(0),
                    )
                });
                let mut items: Vec<String> = order
                    .iter()
                    .map(|&i| COMMANDS[i].title.to_string())
                    .collect();
                // Hints carry the full readable description; the
                // keybinding is structured metadata (rows_meta) so
                // renderers can show both without truncating either.
                let mut meta: Vec<crate::core::palette_info::RowMeta> = order
                    .iter()
                    .map(|&i| {
                        let usage = self
                            .command_usage
                            .get(crate::core::registry::command_id(COMMANDS[i].cmd))
                            .copied()
                            .unwrap_or(0);
                        crate::core::registry::entry(COMMANDS[i].cmd)
                            .map(|e| crate::core::palette_info::meta_for(&e, usage))
                            .unwrap_or_else(|| crate::core::palette_info::RowMeta {
                                title: COMMANDS[i].title.to_string(),
                                description: String::new(),
                                category: "Editor".into(),
                                domain: crate::core::palette_info::Domain::Editor,
                                slug: crate::core::registry::command_id(COMMANDS[i].cmd)
                                    .to_string(),
                                keys: COMMANDS[i].keys.to_string(),
                                usage,
                                kind: crate::core::palette_info::RowKind::Builtin,
                                effect: "runs in place, painted on both surfaces",
                                risk: String::new(),
                                contextual: false,
                            })
                    })
                    .collect();
                let mut hints: Vec<String> = meta.iter().map(|m| m.description.clone()).collect();
                for (pi, ci, title) in self.plugins.commands() {
                    order.push(COMMANDS.len() + plugin_cmds.len());
                    items.push(title);
                    hints.push(
                        self.plugins
                            .plugins
                            .get(pi)
                            .and_then(|p| p.commands.get(ci))
                            .and_then(|c| c.keys.clone())
                            .unwrap_or_else(|| "plugin".to_string()),
                    );
                    let plugin_name = self
                        .plugins
                        .plugins
                        .get(pi)
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| "plugin".to_string());
                    meta.push(crate::core::palette_info::RowMeta {
                        title: items.last().cloned().unwrap_or_default(),
                        description: format!(
                            "Plugin command from {plugin_name}; runs through the plugin host with the same permission flow as built-in commands."
                        ),
                        category: "Plugins".into(),
                        domain: crate::core::palette_info::Domain::Extensions,
                        slug: String::new(),
                        keys: hints.last().cloned().unwrap_or_default(),
                        usage: 0,
                        kind: crate::core::palette_info::RowKind::Plugin,
                        effect: "runs in place, painted on both surfaces",
                        risk: String::new(),
                        contextual: false,
                    });
                    plugin_cmds.push((pi, ci));
                }
                // UE-204: invented AI entries first, tailored to the
                // current context; fuzzy filtering covers them like any
                // other row. cmd_order placeholders keep indices aligned.
                ai_entries = self.invented_ai_entries(crate::core::ai_menu::MenuOrigin::Palette);
                if !ai_entries.is_empty() {
                    let mut all_items: Vec<String> =
                        ai_entries.iter().map(|e| e.title.clone()).collect();
                    let mut all_hints: Vec<String> = ai_entries.iter().map(|e| e.hint()).collect();
                    ai_rows = (0..ai_entries.len()).map(Some).collect();
                    ai_rows.resize(ai_entries.len() + items.len(), None);
                    let mut all_order = vec![usize::MAX; ai_entries.len()];
                    let mut all_meta: Vec<crate::core::palette_info::RowMeta> = ai_entries
                        .iter()
                        .map(|e| crate::core::palette_info::RowMeta {
                            title: e.title.clone(),
                            description: e.description.clone(),
                            category: e.category.to_string(),
                            domain: crate::core::palette_info::Domain::Ai,
                            slug: String::new(),
                            keys: String::new(),
                            usage: 0,
                            kind: crate::core::palette_info::RowKind::Invented,
                            effect: "runs via the agent permission flow",
                            risk: e.risk.label().to_string(),
                            contextual: true,
                        })
                        .collect();
                    all_items.append(&mut items);
                    all_hints.append(&mut hints);
                    all_order.append(&mut order);
                    all_meta.append(&mut meta);
                    cmd_order = all_order;
                    rows_meta = all_meta;
                    (all_items, all_hints)
                } else {
                    cmd_order = order;
                    rows_meta = meta;
                    (items, hints)
                }
            }
            PaletteMode::AiMenu => {
                ai_entries = self.invented_ai_entries(crate::core::ai_menu::MenuOrigin::Editor);
                ai_rows = (0..ai_entries.len()).map(Some).collect();
                (
                    ai_entries.iter().map(|e| e.title.clone()).collect(),
                    ai_entries.iter().map(|e| e.hint()).collect(),
                )
            }
            PaletteMode::Keybindings => {
                // Real shortcut list (UE-16): every command with its
                // binding (or "unbound"); Enter runs it.
                let items: Vec<String> = COMMANDS
                    .iter()
                    .map(|c| {
                        if c.keys.is_empty() {
                            format!("{}  —  unbound", c.title)
                        } else {
                            format!("{}  —  {}", c.title, c.keys)
                        }
                    })
                    .collect();
                rows_meta = COMMANDS
                    .iter()
                    .map(|c| {
                        let usage = self
                            .command_usage
                            .get(crate::core::registry::command_id(c.cmd))
                            .copied()
                            .unwrap_or(0);
                        crate::core::registry::entry(c.cmd)
                            .map(|e| crate::core::palette_info::meta_for(&e, usage))
                            .expect("every COMMANDS row is registered")
                    })
                    .collect();
                let hints: Vec<String> = rows_meta.iter().map(|m| m.description.clone()).collect();
                (items, hints)
            }
            PaletteMode::Bookmarks => {
                // UE-41: every bookmark as path:line; the line text is the hint.
                let mut sorted = self.bookmarks.clone();
                sorted.sort();
                let items: Vec<String> = sorted
                    .iter()
                    .map(|(path, line)| {
                        format!(
                            "{}:{}",
                            crate::search::relative(&self.explorer.root, path),
                            line + 1
                        )
                    })
                    .collect();
                let hints: Vec<String> = sorted
                    .iter()
                    .map(|(path, line)| {
                        self.editors
                            .iter()
                            .find(|e| e.doc.path.as_ref() == Some(path))
                            .map(|e| e.doc.line_str(*line).trim().to_owned())
                            .unwrap_or_default()
                    })
                    .collect();
                (items, hints)
            }
            PaletteMode::OpenEditors => {
                // UE-42: tabs in order, with dirty/pinned/active markers.
                let items: Vec<String> = self
                    .editors
                    .iter()
                    .enumerate()
                    .map(|(i, e)| {
                        let mut label = e.doc.name();
                        if self.pinned_tabs.contains(&e.doc.id) {
                            label = format!("📌 {label}");
                        }
                        if e.doc.is_dirty() {
                            label.push_str(" ●");
                        }
                        if i == self.active {
                            label.push_str(" (active)");
                        }
                        label
                    })
                    .collect();
                let hints: Vec<String> = self
                    .editors
                    .iter()
                    .map(|e| {
                        e.doc
                            .path
                            .as_ref()
                            .map(|p| crate::search::relative(&self.explorer.root, p))
                            .unwrap_or_else(|| "untitled".to_owned())
                    })
                    .collect();
                (items, hints)
            }
            PaletteMode::Plugins => {
                let mut items = vec![
                    "Plugins: Reload".to_string(),
                    "Plugins: Reinstall Bundled Plugins".to_string(),
                ];
                let mut hints = vec![
                    "re-read the plugin folders".to_string(),
                    "rewrite ~/.cache/termed/plugins".to_string(),
                ];
                if self.plugins.plugins.is_empty() {
                    items.push("No plugins found — press Enter to look again".to_string());
                    hints.push(String::new());
                }
                for p in &self.plugins.plugins {
                    items.push(format!(
                        "{} {}  —  {}",
                        if p.enabled { "[on]" } else { "[off]" },
                        p.name,
                        p.status()
                    ));
                    hints.push(p.dir.to_string_lossy().into_owned());
                }
                (items, hints)
            }
            PaletteMode::Files => {
                // Recent files first (UE-15), then the project list.
                let mut files: Vec<String> = self.recent_files.clone();
                let mut hints: Vec<String> = files.iter().map(|_| "recent".to_string()).collect();
                for f in self.cached_project_files(50_000).to_vec() {
                    if !files.contains(&f) {
                        hints.push(
                            Path::new(&f)
                                .parent()
                                .map(|p| p.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                        );
                        files.push(f);
                    }
                }
                (files, hints)
            }
            PaletteMode::Themes => (
                theme::theme_names().iter().map(|s| s.to_string()).collect(),
                Vec::new(),
            ),
            PaletteMode::Languages => {
                let mut names: Vec<String> = highlight::syntax_set()
                    .syntaxes()
                    .iter()
                    .filter(|s| !s.hidden)
                    .map(|s| s.name.clone())
                    .collect();
                names.sort_by_key(|n| n.to_lowercase());
                names.dedup();
                (names, Vec::new())
            }
            PaletteMode::AgentModels => {
                // Free models first: they need no account.
                let mut models = self.agent.models.clone();
                models.sort_by_key(|(v, _)| !is_free_model(v));
                models
                    .into_iter()
                    .map(|(v, name)| {
                        let hint = if is_free_model(&v) {
                            format!("{name} · free")
                        } else {
                            name
                        };
                        (v, hint)
                    })
                    .unzip()
            }
            PaletteMode::AgentPicker => self
                .agent
                .available
                .iter()
                .map(|a| {
                    let hint = if a.builtin {
                        "built-in · provider configured in AI settings"
                    } else if a.free {
                        "free, no account"
                    } else {
                        "may need sign-in"
                    };
                    (a.name.clone(), hint.to_string())
                })
                .unzip(),
            PaletteMode::Settings
            | PaletteMode::AgentSettings
            | PaletteMode::SubAgents
            | PaletteMode::SubAgentSettings
            | PaletteMode::Skills
            | PaletteMode::SkillActions
            | PaletteMode::PluginActions
            | PaletteMode::PluginCommands
            | PaletteMode::Input
            | PaletteMode::ConfirmRemoveSkill
            | PaletteMode::ConfirmRemoveSubAgent
            | PaletteMode::Backends => self.management_items(mode),
            PaletteMode::List => (
                self.list_rows.iter().map(|r| r.0.clone()).collect(),
                self.list_rows.iter().map(|r| r.1.clone()).collect(),
            ),
            PaletteMode::GotoLine | PaletteMode::SaveAs => (Vec::new(), Vec::new()),
            // These are built directly where they are opened (the context menu
            // needs the caret word, references need a project scan).
            PaletteMode::Review => (
                self.management
                    .locations
                    .iter()
                    .map(|l| {
                        format!(
                            "{}:{}",
                            crate::search::relative(&self.explorer.root, &l.path),
                            l.line + 1
                        )
                    })
                    .collect(),
                Vec::new(),
            ),
            PaletteMode::LspList => (Vec::new(), Vec::new()),
            PaletteMode::OptionPicker => match &self.management.picker {
                Some(picker) => {
                    let mut items: Vec<String> = picker
                        .options
                        .iter()
                        .enumerate()
                        .map(|(i, o)| {
                            if picker.multi {
                                format!(
                                    "{} {}",
                                    if picker.checked[i] { "[x]" } else { "[ ]" },
                                    o.label
                                )
                            } else if o.value == picker.current {
                                format!("✓ {}", o.label)
                            } else {
                                o.label.clone()
                            }
                        })
                        .collect();
                    let mut hints: Vec<String> = picker
                        .options
                        .iter()
                        .map(|o| o.description.clone())
                        .collect();
                    if picker.multi {
                        items.push("✓ Done — apply selection".into());
                        hints.push(
                            "Apply the checked options (none checked = automatic/all)".into(),
                        );
                    }
                    (items, hints)
                }
                None => (Vec::new(), Vec::new()),
            },
            PaletteMode::ContextMenu | PaletteMode::Locations | PaletteMode::Inspect => (
                self.management
                    .context_commands
                    .iter()
                    .map(|c| {
                        crate::commands::COMMANDS
                            .iter()
                            .find(|i| i.cmd == *c)
                            .map(|i| i.title.to_string())
                            .unwrap_or_else(|| format!("{c:?}"))
                    })
                    .collect(),
                Vec::new(),
            ),
        };
        let mut input = if mode == PaletteMode::Input {
            self.management
                .edit
                .as_ref()
                .map(|e| e.value.clone())
                .unwrap_or_default()
        } else {
            String::new()
        };
        if mode == PaletteMode::SaveAs
            && let Some(e) = self.editor()
        {
            input = match &e.doc.path {
                Some(p) => p
                    .strip_prefix(&self.explorer.root)
                    .unwrap_or(p)
                    .to_string_lossy()
                    .into_owned(),
                None => String::new(),
            };
        }
        let restore_theme = (mode == PaletteMode::Themes).then(|| self.theme.name.clone());
        let cursor = input.chars().count();
        self.palette = Some(Palette {
            mode,
            input_selected: mode == PaletteMode::Input && !input.is_empty(),
            input,
            cursor,
            items,
            hints,
            filtered: Vec::new(),
            ranked_query: None,
            ranked_tail: Vec::new(),
            selected: 0,
            scroll: 0,
            restore_theme,
            plugin_cmds,
            cmd_order,
            ai_entries,
            ai_rows,
            rows_meta,
            filters: crate::core::palette_info::PaletteFilters::default(),
        });
        self.refilter();
        if mode == PaletteMode::Themes
            && let Some(p) = &mut self.palette
            && let Some(i) = p
                .filtered
                .iter()
                .position(|s| p.items[s.index] == self.theme.name)
        {
            p.selected = i;
        }
        if mode == PaletteMode::Languages {
            let lang = self
                .editor()
                .map(|e| e.language().to_string())
                .unwrap_or_default();
            if let Some(p) = &mut self.palette
                && let Some(i) = p.filtered.iter().position(|s| p.items[s.index] == lang)
            {
                p.selected = i;
            }
        }
        // UE-228: palettes carrying invented rows enrich live; every
        // other mode leaves any previous round to its generation guard.
        match mode {
            PaletteMode::Commands => {
                self.start_menu_enrichment(crate::core::ai_menu::MenuOrigin::Palette)
            }
            PaletteMode::AiMenu => {
                self.start_menu_enrichment(crate::core::ai_menu::MenuOrigin::Editor)
            }
            _ => {}
        }
    }

    pub(in crate::app) fn palette_key(&mut self, code: KeyCode, ctrl: bool) {
        // UE-228: merge any streamed enrichment before handling the key
        // (the tick hook merges without a keypress; this is the fallback).
        self.poll_menu_enrichment();
        if code == KeyCode::Esc {
            self.close_menu_enrichment();
        }
        if self
            .palette
            .as_ref()
            .is_some_and(|p| p.mode == PaletteMode::Input)
            && matches!(code, KeyCode::Up | KeyCode::Down)
            && self.step_numeric_edit(code == KeyCode::Up)
        {
            return;
        }
        let Some(p) = &mut self.palette else { return };
        let n = p.filtered.len();
        let mut moved = false;
        if code == KeyCode::Char('a') && ctrl {
            p.input_selected = true;
            return;
        }
        if p.input_selected && matches!(code, KeyCode::Backspace | KeyCode::Delete) {
            p.input.clear();
            p.cursor = 0;
            p.input_selected = false;
            self.refilter();
            return;
        }
        if p.input_selected && matches!(code, KeyCode::Char(_)) && !ctrl {
            p.input.clear();
            p.cursor = 0;
            p.input_selected = false;
        }
        if matches!(
            code,
            KeyCode::Left | KeyCode::Right | KeyCode::Home | KeyCode::End
        ) {
            p.input_selected = false;
        }
        // Focus filters (command/keybinding palettes carry row
        // metadata): Tab cycles domain, Ctrl+K category, Ctrl+R
        // recent, Ctrl+B has-keybinding, Ctrl+I invented cycle,
        // Ctrl+E effect class, Ctrl+0 clears all. Filters compose
        // with the fuzzy query; changing one invalidates the ranked
        // cache so refilter re-ranks the full set.
        if !p.rows_meta.is_empty() {
            let mut changed = true;
            match (code, ctrl) {
                (KeyCode::Tab, false) => p.filters.cycle_domain(),
                (KeyCode::Char('r'), true) => p.filters.recent_only = !p.filters.recent_only,
                (KeyCode::Char('b'), true) => p.filters.bound_only = !p.filters.bound_only,
                (KeyCode::Char('i'), true) => p.filters.cycle_invented(),
                (KeyCode::Char('e'), true) => p.filters.cycle_effect(),
                (KeyCode::Char('0'), true) => p.filters.clear(),
                (KeyCode::Char('k'), true) => {
                    let mut cats: Vec<String> = Vec::new();
                    for m in &p.rows_meta {
                        if !cats.contains(&m.category) {
                            cats.push(m.category.clone());
                        }
                    }
                    cats.sort();
                    p.filters.category = match &p.filters.category {
                        None => cats.into_iter().next(),
                        Some(cur) => {
                            let pos = cats.iter().position(|c| c == cur);
                            pos.and_then(|i| cats.into_iter().nth(i + 1))
                        }
                    };
                }
                _ => changed = false,
            }
            if changed {
                p.ranked_query = None;
                p.ranked_tail = Vec::new();
                self.refilter();
                return;
            }
        }
        match code {
            KeyCode::Esc => {
                if p.mode == PaletteMode::Input {
                    self.palette = None;
                    self.cancel_setting_edit();
                    return;
                }
                if p.mode == PaletteMode::OptionPicker {
                    self.picker_cancel();
                    return;
                }
                if let Some(t) = p.restore_theme.take() {
                    self.set_theme(&t);
                }
                self.palette = None;
                return;
            }
            KeyCode::Enter => {
                self.palette_accept();
                return;
            }
            KeyCode::Up => {
                if n > 0 {
                    p.selected = (p.selected + n - 1) % n;
                }
                moved = true;
            }
            KeyCode::Down => {
                if n > 0 {
                    p.selected = (p.selected + 1) % n;
                }
                moved = true;
            }
            KeyCode::PageUp => {
                p.selected = p.selected.saturating_sub(10);
                moved = true;
            }
            KeyCode::PageDown => {
                p.selected = (p.selected + 10).min(n.saturating_sub(1));
                moved = true;
            }
            KeyCode::Left => p.cursor = p.cursor.saturating_sub(1),
            KeyCode::Right => p.cursor = (p.cursor + 1).min(p.input.chars().count()),
            KeyCode::Home => p.cursor = 0,
            KeyCode::End => p.cursor = p.input.chars().count(),
            KeyCode::Backspace => {
                if ctrl {
                    p.input.clear();
                    p.cursor = 0;
                } else if p.cursor > 0 {
                    let b = byte_at(&p.input, p.cursor - 1);
                    p.input.remove(b);
                    p.cursor -= 1;
                }
                self.refilter();
                return;
            }
            KeyCode::Delete => {
                if p.cursor < p.input.chars().count() {
                    p.input.remove(byte_at(&p.input, p.cursor));
                }
                self.refilter();
                return;
            }
            KeyCode::Char(c) if !ctrl => {
                let b = byte_at(&p.input, p.cursor);
                p.input.insert(b, c);
                p.cursor += 1;
                self.refilter();
                return;
            }
            _ => {}
        }
        if moved
            && p.mode == PaletteMode::Themes
            && let Some(s) = p.filtered.get(p.selected)
        {
            let name = p.items[s.index].clone();
            self.set_theme(&name);
        }
    }

    pub(in crate::app) fn palette_accept(&mut self) {
        // UE-228: the menu is closing; late enrichment chunks drop.
        self.close_menu_enrichment();
        let Some(p) = self.palette.take() else { return };
        let chosen = p.filtered.get(p.selected).map(|s| p.items[s.index].clone());
        match p.mode {
            PaletteMode::Commands => {
                if let Some(entry) = p
                    .filtered
                    .get(p.selected)
                    .and_then(|s| p.ai_rows.get(s.index).copied().flatten())
                    .and_then(|i| p.ai_entries.get(i).cloned())
                {
                    self.run_invented_ai(&entry);
                } else if let Some(s) = p.filtered.get(p.selected) {
                    let mapped = p.cmd_order.get(s.index).copied().unwrap_or(s.index);
                    if let Some(cmd) = COMMANDS.get(mapped) {
                        self.run(cmd.cmd);
                    } else if let Some(&(pi, ci)) = p.plugin_cmds.get(mapped - COMMANDS.len()) {
                        self.run_plugin(pi, ci);
                    }
                }
            }
            PaletteMode::Keybindings => {
                if let Some(s) = p.filtered.get(p.selected)
                    && let Some(cmd) = COMMANDS.get(s.index)
                {
                    self.run(cmd.cmd);
                }
            }
            PaletteMode::List => {
                if let Some(s) = p.filtered.get(p.selected) {
                    let index = s.index;
                    self.list_accept(index);
                }
            }
            PaletteMode::Bookmarks => {
                // Items were built from the sorted bookmark list; the
                // filtered index maps straight back into it.
                let mut sorted = self.bookmarks.clone();
                sorted.sort();
                if let Some(s) = p.filtered.get(p.selected)
                    && let Some((path, line)) = sorted.get(s.index).cloned()
                {
                    self.record_nav();
                    self.open_file(&path);
                    if let Some(e) = self.editor_mut() {
                        e.goto_line(line);
                        e.scroll_into_view();
                    }
                    self.focus = Focus::Editor;
                }
            }
            PaletteMode::OpenEditors => {
                if let Some(s) = p.filtered.get(p.selected)
                    && s.index < self.editors.len()
                {
                    self.active = s.index;
                    self.focus = Focus::Editor;
                    if let Some(e) = self.editor_mut() {
                        e.scroll_into_view();
                    }
                }
            }
            PaletteMode::Plugins => {
                if let Some(s) = p.filtered.get(p.selected) {
                    match s.index {
                        0 => {
                            self.cancel_automation();
                            self.plugins.reload();
                        }
                        1 => {
                            self.cancel_automation();
                            if let Err(e) = plugin::install_bundled() {
                                self.toast(
                                    format!("Cannot install plugins: {e}"),
                                    ToastKind::Error,
                                );
                            }
                            self.plugins.reload();
                        }
                        i if i >= 2 => {
                            let pi = i - 2;
                            if self.plugins.plugins.get(pi).is_some() {
                                self.management.plugin = Some(pi);
                                self.open_palette(PaletteMode::PluginActions);
                                return;
                            }
                        }
                        _ => {}
                    }
                    // Stay in the manager so the new state is visible.
                    self.open_palette(PaletteMode::Plugins);
                }
            }
            PaletteMode::Settings
            | PaletteMode::AgentSettings
            | PaletteMode::SubAgents
            | PaletteMode::SubAgentSettings
            | PaletteMode::Skills
            | PaletteMode::SkillActions
            | PaletteMode::PluginActions
            | PaletteMode::PluginCommands
            | PaletteMode::Input
            | PaletteMode::ConfirmRemoveSkill
            | PaletteMode::ConfirmRemoveSubAgent
            | PaletteMode::Backends => {
                self.management_accept(
                    p.mode,
                    p.filtered.get(p.selected).map(|s| s.index),
                    p.input,
                );
            }
            PaletteMode::ContextMenu | PaletteMode::AiMenu => {
                if let Some(entry) = p
                    .filtered
                    .get(p.selected)
                    .and_then(|s| p.ai_rows.get(s.index).copied().flatten())
                    .and_then(|i| p.ai_entries.get(i).cloned())
                {
                    self.run_invented_ai(&entry);
                } else if let Some(s) = p.filtered.get(p.selected)
                    && let Some(&cmd) = self.management.context_commands.get(s.index)
                {
                    self.run(cmd);
                }
            }
            PaletteMode::Locations => {
                if let Some(s) = p.filtered.get(p.selected)
                    && let Some(loc) = self.management.locations.get(s.index).cloned()
                {
                    self.open_file(&loc.path);
                    if let Some(e) = self.editor_mut() {
                        let at = e.doc.idx(loc.line, loc.col);
                        e.sel = Selection::caret(at);
                        e.center_on_cursor();
                        e.scroll_into_view();
                    }
                    self.focus = Focus::Editor;
                }
            }
            PaletteMode::Review => {
                if let Some(s) = p.filtered.get(p.selected)
                    && let Some(loc) = self.management.locations.get(s.index).cloned()
                {
                    self.open_file(&loc.path);
                    if let Some(e) = self.editor_mut() {
                        let at = e.doc.idx(loc.line, loc.col);
                        e.sel = Selection::caret(at);
                        e.center_on_cursor();
                        e.scroll_into_view();
                    }
                    self.focus = Focus::Editor;
                    // The row is a location, not a permission slip: the edit
                    // itself still goes through the normal editor review.
                    if let Some(proposal) = self
                        .management
                        .review
                        .proposals
                        .iter()
                        .find(|pr| pr.path == loc.path && pr.line == loc.line)
                        .cloned()
                        && !proposal.old.is_empty()
                        && proposal.old != proposal.new
                    {
                        self.toast(
                            format!("{} — {}", proposal.summary, proposal.kind.label()),
                            ToastKind::Info,
                        );
                    }
                }
            }
            PaletteMode::Inspect => {}
            PaletteMode::LspList => {
                if let Some(s) = p.filtered.get(p.selected) {
                    self.lsp_list_accept(s.index);
                }
            }
            PaletteMode::OptionPicker => {
                if let Some(s) = p.filtered.get(p.selected) {
                    self.picker_accept(s.index);
                }
            }
            PaletteMode::Files => {
                if let Some(f) = chosen {
                    let path = self.explorer.root.join(f);
                    self.open_file(&path);
                }
            }
            PaletteMode::Themes => {
                if let Some(t) = chosen {
                    self.set_theme(&t);
                    self.persist_editor_preferences();
                }
            }
            PaletteMode::AgentModels => {
                if let Some(v) = chosen {
                    let mut prefs = self.preferences.clone();
                    prefs.agent.model = v.clone();
                    let saved = self.ensure_preferences_writable().and_then(|_| {
                        if self.agent.is_working() || self.automation.busy() {
                            anyhow::bail!("Stop the AI turn before changing its model");
                        }
                        prefs.save(&self.explorer.root)
                    });
                    if let Err(e) = saved {
                        self.toast(format!("Model not saved: {e:#}"), ToastKind::Error);
                    } else {
                        self.preferences = prefs;
                        self.agent.options.model = v.clone();
                        self.agent.set_model(&v);
                        self.local_diagnostics = None;
                        self.diagnostics_loading = false;
                        self.diagnostics_rx = None;
                    }
                }
                self.focus = Focus::Agent;
            }
            PaletteMode::AgentPicker => {
                if let Some(spec) = p
                    .filtered
                    .get(p.selected)
                    .and_then(|s| self.agent.available.get(s.index))
                    .cloned()
                {
                    let mut prefs = self.preferences.clone();
                    let custom = std::env::var("TERMED_AGENT").ok().filter(|command| {
                        let args = crate::plugin::split_command(command);
                        args.first() == Some(&spec.program)
                            && args.get(1..) == Some(spec.args.as_slice())
                    });
                    if spec.builtin {
                        prefs.agent.backend = "builtin".into();
                    } else if let Some(command) = custom {
                        // A display name derived from TERMED_AGENT is not a
                        // discoverable backend after the environment changes.
                        // Persist the command itself for future launches.
                        prefs.agent.backend = "custom".into();
                        prefs.agent.command = command;
                    } else {
                        prefs.agent.backend = spec.name;
                    }
                    if let Err(e) = self.save_preferences(prefs) {
                        self.toast(format!("Agent settings: {e:#}"), ToastKind::Error);
                        return;
                    }
                    self.setup_bridge();
                    self.local_diagnostics = None;
                    self.diagnostics_loading = false;
                    self.diagnostics_rx = None;
                    self.agent.start();
                }
                self.show_agent = true;
                self.focus = Focus::Agent;
            }
            PaletteMode::Languages => {
                if let (Some(name), Some(e)) = (chosen, self.editors.get_mut(self.active))
                    && let Some(s) = highlight::syntax_set().find_syntax_by_name(&name)
                {
                    e.hl.set_syntax(s);
                }
            }
            PaletteMode::GotoLine => {
                let mut parts = p.input.trim().split(':');
                let line = parts.next().and_then(|s| s.parse::<usize>().ok());
                let col = parts.next().and_then(|s| s.parse::<usize>().ok());
                if let (Some(l), Some(e)) = (line, self.editors.get_mut(self.active)) {
                    e.goto_line(l.saturating_sub(1));
                    if let Some(c) = col {
                        let (line, _) = e.cursor();
                        e.move_to(line, c.saturating_sub(1), false);
                    }
                }
                self.focus = Focus::Editor;
            }
            PaletteMode::SaveAs => {
                let input = p.input.trim().to_string();
                if input.is_empty() {
                    return;
                }
                let path = {
                    let raw = PathBuf::from(&input);
                    if raw.is_absolute() {
                        raw
                    } else {
                        self.explorer.root.join(raw)
                    }
                };
                let result = if let Some(e) = self.editors.get_mut(self.active) {
                    let export = e.doc.is_read_only();
                    e.doc.save_as(&path).map(|()| {
                        if !export {
                            let first = e.doc.line_str(0);
                            e.hl.set_syntax(highlight::detect_syntax(Some(&path), &first));
                        }
                        export
                    })
                } else {
                    return;
                };
                match result {
                    Ok(export) => self.toast(
                        format!(
                            "{} {}",
                            if export { "Exported" } else { "Saved" },
                            path.display()
                        ),
                        ToastKind::Success,
                    ),
                    Err(e) => {
                        self.toast(format!("Save As failed: {e:#}"), ToastKind::Error);
                        return;
                    }
                }
                self.project_files = None;
                self.explorer.refresh();
                self.explorer.reveal(&path);
            }
        }
    }
}
