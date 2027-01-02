//! App methods: surfaces (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn notebook_write_back(&mut self, nb: &crate::core::notebook::Notebook) {
        let text = nb.to_json_string();
        if let Some(e) = self.editor_mut() {
            e.replace_document(&text);
        }
    }

    pub(in crate::app) fn notebook_ensure_kernel(
        &mut self,
        nb: &crate::core::notebook::Notebook,
    ) -> Result<(), String> {
        let alive = self.notebook_kernel.as_mut().is_some_and(|k| k.is_alive());
        if !alive {
            let cwd = self
                .editor()
                .and_then(|e| e.doc.path.clone())
                .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                .unwrap_or_else(|| self.explorer.root.clone());
            self.notebook_kernel = Some(crate::core::notebook::KernelSession::spawn_for_notebook(
                nb, &cwd,
            )?);
        }
        Ok(())
    }

    /// UE-334: applied extension contributions; keybindings merge into
    /// the live user keybindings (user bindings win), languages and
    /// themes are listed with first-wins resolution.
    pub(in crate::app) fn extension_contributions_list(&mut self) {
        self.extensions_scan();
        // Merge contributed keybindings under user bindings.
        let contributed = self.extension_registry.contributed_keybinding_pairs();
        let mut merged = 0usize;
        for (chord, command_id) in &contributed {
            if !self.user_keybindings.iter().any(|b| &b.keys == chord) {
                self.user_keybindings
                    .push(crate::core::keybindings::KeyBinding {
                        keys: chord.clone(),
                        command_id: command_id.clone(),
                        line: 0,
                    });
                merged += 1;
            }
        }
        let themes = self.extension_registry.applied_themes();
        let languages = self.extension_registry.applied_languages();
        let conflicts = self.extension_registry.contribution_conflicts();
        let mut rows = vec![(
            format!(
                "🧩 {} theme(s) · {} language(s) · {} keybinding(s) applied ({} merged, {} conflict(s))",
                themes.len(),
                languages.len(),
                contributed.len(),
                merged,
                conflicts.len()
            ),
            "first claimant wins; user keybindings override".to_string(),
            String::new(),
        )];
        for (ext, theme) in &themes {
            rows.push((
                format!("🎨 {} ({})", theme.label, theme.id),
                format!("{ext} · {}", theme.path),
                String::new(),
            ));
        }
        for (ext, lang) in &languages {
            rows.push((
                format!("🗣 {} [{}]", lang.id, lang.extensions.join(" ")),
                format!("{ext} · aliases: {}", lang.aliases.join(", ")),
                String::new(),
            ));
        }
        for (chord, command_id) in &contributed {
            rows.push((
                format!("⌨ {chord} → {command_id}"),
                "contributed keybinding (live)".to_string(),
                String::new(),
            ));
        }
        if themes.is_empty() && languages.is_empty() && contributed.is_empty() {
            rows.push((
                "No contributed themes/languages/keybindings".to_string(),
                "Install an extension with contributes.* in .termed/extensions".to_string(),
                String::new(),
            ));
        }
        self.open_list(ListKind::Info, rows);
    }

    pub(in crate::app) fn remote_resolve(&self, alias: &str) -> crate::core::remote::ResolvedHost {
        let config_path = dirs_home().join(".ssh/config");
        let text = std::fs::read_to_string(&config_path).unwrap_or_default();
        let config = crate::core::remote::parse_ssh_config(&text).unwrap_or_default();
        config.resolve(alias)
    }

    pub(in crate::app) fn remote_browse_start(&mut self) {
        let Some((host, _)) = self.remote_browse.clone() else {
            self.toast(
                "Pick a host first (Remote: SSH Hosts, Enter connects and selects it)",
                ToastKind::Info,
            );
            self.remote_hosts_list();
            return;
        };
        let _ = host;
        self.remote_browse_fetch();
    }

    /// UE-335: list a remote directory over SSH, off the UI thread.
    pub(in crate::app) fn remote_browse_fetch(&mut self) {
        let Some((alias, path)) = self.remote_browse.clone() else {
            return;
        };
        let host = self.remote_resolve(&alias);
        let options = crate::core::remote::SshOptions::default();
        let argv = crate::core::remote::list_dir_argv(&host, &options, &path);
        self.toast(format!("Listing {alias}:{path} …"), ToastKind::Info);
        self.job_runner
            .submit(format!("remote-browse:{alias}:{path}"), move || {
                run_argv_capture(&argv)
            });
    }

    pub(in crate::app) fn remote_browse_show(&mut self, text: &str) {
        let Some((alias, path)) = self.remote_browse.clone() else {
            return;
        };
        let entries = crate::core::remote::parse_ls_output(text, &path);
        let mut rows = vec![(
            format!("🌐 {alias}:{path}"),
            format!("{} entries — Enter opens / descends", entries.len()),
            String::new(),
        )];
        if path != "~" && path != "/" {
            let parent =
                crate::core::remote::remote_parent(&path).unwrap_or_else(|| "~".to_string());
            rows.push((
                "📁 ..".to_string(),
                "parent".to_string(),
                format!("{parent}/"),
            ));
        }
        for e in &entries {
            let icon = if e.is_dir {
                "📁"
            } else if e.is_symlink {
                "🔗"
            } else {
                "📄"
            };
            let hint = match e.size {
                Some(size) => format!("{size} bytes · {}", e.modified.as_deref().unwrap_or("")),
                None => e.modified.clone().unwrap_or_default(),
            };
            let payload = if e.is_dir {
                format!("{}/", e.path)
            } else {
                e.path.clone()
            };
            rows.push((format!("{icon} {}", e.name), hint, payload));
        }
        self.open_list(ListKind::RemoteBrowse, rows);
    }

    /// UE-336: sync presence + comment threads through the shared
    /// directory transport (.termed/collab in the workspace).
    pub(in crate::app) fn collab_sync(&mut self) {
        let dir = self.explorer.root.join(".termed/collab");
        let transport = crate::core::collab::CollabTransport::new(dir, self.collab_peer_id.clone());
        let now = now_ms();
        let (line, col) = self.editor().map(|e| e.cursor()).unwrap_or((0, 0));
        let me = crate::core::collab::Peer {
            id: self.collab_peer_id.clone(),
            name: self.collab_peer_id.clone(),
            color: crate::core::collab::color_for_id(&self.collab_peer_id),
            file: self.rel_current_file(),
            cursor: crate::core::collab::CursorPos { line, col },
            selection: None,
            last_seen_ms: now,
        };
        let mut notes = Vec::new();
        if let Err(e) = transport.publish_presence(&me) {
            notes.push(format!("presence publish: {e}"));
        }
        if let Err(e) = transport.publish_threads(&self.collab_threads) {
            notes.push(format!("threads publish: {e}"));
        }
        let peers = transport.poll_presence(now);
        for peer in &peers {
            self.collab_presence.upsert(peer.clone());
        }
        // UE-316: merge remote replies/resolutions instead of only
        // adopting threads when the local store is empty.
        if let Some(threads) = transport.poll_threads() {
            self.collab_threads.merge(&threads);
        }
        if notes.is_empty() {
            self.toast(
                format!(
                    "Collab synced: {} peer(s) online, {} open thread(s)",
                    peers.len(),
                    self.collab_threads.open_count(None)
                ),
                ToastKind::Success,
            );
        } else {
            self.toast(notes.join("; "), ToastKind::Error);
        }
        // UE-336: socket session (when live) gets the same presence +
        // threads; directory transport above is kept, not replaced.
        self.collab_socket_broadcast();
        self.collab_panel();
    }

    /// Local peer record for presence broadcasts (both transports).
    pub(in crate::app) fn collab_me(&self) -> crate::core::collab::Peer {
        let (line, col) = self.editor().map(|e| e.cursor()).unwrap_or((0, 0));
        crate::core::collab::Peer {
            id: self.collab_peer_id.clone(),
            name: self.collab_peer_id.clone(),
            color: crate::core::collab::color_for_id(&self.collab_peer_id),
            file: self.rel_current_file(),
            cursor: crate::core::collab::CursorPos { line, col },
            selection: None,
            last_seen_ms: now_ms(),
        }
    }

    /// UE-336: start hosting a socket collab session on loopback
    /// (ephemeral port; the toast carries the address to share).
    pub(in crate::app) fn collab_socket_host(&mut self) {
        if let Some(addr) = self
            .collab_socket
            .as_ref()
            .and_then(|t| t.local_addr())
        {
            self.toast(
                format!("Collab socket already hosting at {addr} — peers join that address"),
                ToastKind::Info,
            );
            self.collab_panel();
            return;
        }
        let mut transport = crate::core::collab_socket::SocketTransport::new(
            self.collab_peer_id.clone(),
            self.collab_peer_id.clone(),
        );
        match transport.listen_loopback(0) {
            Ok(addr) => {
                self.collab_socket = Some(transport);
                self.toast(
                    format!("Collab socket hosting at {addr} — Collaboration: Join Socket Session on the peer"),
                    ToastKind::Success,
                );
            }
            Err(e) => self.toast(format!("Collab socket listen failed: {e}"), ToastKind::Error),
        }
        self.collab_panel();
    }

    /// UE-336: join a hosted socket session (`host:port` from the
    /// prompt). Presence + threads broadcast immediately on connect.
    pub(crate) fn collab_socket_join(&mut self, addr: &str) {
        let addr: std::net::SocketAddr = match addr.trim().parse() {
            Ok(addr) => addr,
            Err(_) => {
                self.toast(
                    format!("Not a socket address: '{}' (want host:port)", addr.trim()),
                    ToastKind::Error,
                );
                return;
            }
        };
        if self.collab_socket.is_none() {
            self.collab_socket = Some(crate::core::collab_socket::SocketTransport::new(
                self.collab_peer_id.clone(),
                self.collab_peer_id.clone(),
            ));
        }
        let joined = self
            .collab_socket
            .as_mut()
            .expect("socket just ensured")
            .connect(addr, std::time::Duration::from_secs(5));
        match joined {
            Ok(()) => {
                self.collab_socket_broadcast();
                self.toast(format!("Collab socket joined {addr}"), ToastKind::Success);
            }
            Err(e) => self.toast(format!("Collab socket join {addr} failed: {e}"), ToastKind::Error),
        }
        self.collab_panel();
    }

    /// UE-336: end the socket session (bye to peers, drop listener).
    pub(in crate::app) fn collab_socket_stop(&mut self) {
        match self.collab_socket.take() {
            Some(mut transport) => {
                transport.shutdown();
                self.toast("Collab socket session stopped", ToastKind::Info);
            }
            None => self.toast("No collab socket session running", ToastKind::Info),
        }
        self.collab_panel();
    }

    /// Broadcast presence + thread snapshot to socket peers, if any.
    pub(in crate::app) fn collab_socket_broadcast(&mut self) {
        if self.collab_socket.is_none() {
            return;
        }
        let me = self.collab_me();
        let threads = self.collab_threads.clone();
        if let Some(transport) = &mut self.collab_socket {
            transport.broadcast(&crate::core::collab_socket::CollabFrame::Presence(me));
            transport.broadcast(&crate::core::collab_socket::CollabFrame::Threads(threads));
        }
    }

    /// UE-336: UI-tick poll of the socket session — presence upserts,
    /// thread snapshots merge, hello/bye surface as toasts, and our
    /// own presence+threads rebroadcast on the 2s heartbeat. Called
    /// from `poll_task_watcher` (the tick's live-work hook).
    pub(in crate::app) fn collab_socket_poll(&mut self) -> bool {
        use crate::core::collab_socket::CollabFrame;
        let Some(transport) = &mut self.collab_socket else {
            return false;
        };
        let frames = transport.poll();
        let due = transport.due_broadcast(now_ms());
        let mut changed = !frames.is_empty();
        let mut greet_back = false;
        for (_addr, frame) in frames {
            match frame {
                CollabFrame::Hello { peer_id, .. } => {
                    if peer_id != self.collab_peer_id {
                        self.toast(format!("Collab peer {peer_id} joined (socket)"), ToastKind::Info);
                        greet_back = true;
                    }
                }
                CollabFrame::Presence(peer) => {
                    if peer.id != self.collab_peer_id {
                        self.collab_presence.upsert(peer);
                    }
                }
                CollabFrame::Threads(store) => {
                    if self.collab_threads.merge(&store) > 0 {
                        changed = true;
                    }
                }
                CollabFrame::Op { file, op, .. } => {
                    // Presence/threads are the mounted socket surface;
                    // remote text ops are surfaced, not auto-applied
                    // to buffers (OT apply hook is a named partial).
                    self.toast(
                        format!("Collab op for {file} received over socket (not auto-applied): {op:?}"),
                        ToastKind::Info,
                    );
                }
                CollabFrame::Bye { peer_id } => {
                    if peer_id != self.collab_peer_id {
                        self.toast(format!("Collab peer {peer_id} left (socket)"), ToastKind::Info);
                    }
                }
            }
        }
        if greet_back || due {
            self.collab_socket_broadcast();
        }
        changed
    }

    pub(in crate::app) fn http_env_resolver(&self) -> Option<crate::core::http_env::EnvResolver> {
        if self.http_env_name.is_empty() {
            return None;
        }
        let root = self.explorer.root.clone();
        for rel in [".env", "http-client.env.json", ".termed/http-env.json"] {
            let Ok(text) = std::fs::read_to_string(root.join(rel)) else {
                continue;
            };
            if rel.ends_with(".json") {
                if let Ok(envs) = crate::core::http_env::parse_json_envs(&text)
                    && let Some(env) = envs.into_iter().find(|e| e.name == self.http_env_name)
                {
                    return Some(crate::core::http_env::EnvResolver::from_layers(vec![env]));
                }
            } else if self.http_env_name == "default"
                && let Ok(env) = crate::core::http_env::parse_dotenv("default", &text)
            {
                return Some(crate::core::http_env::EnvResolver::from_layers(vec![env]));
            }
        }
        None
    }

    pub(in crate::app) fn data_grid_list(&mut self) {
        if self.data_table.is_none() && !self.load_data_table() {
            return;
        }
        let Some(table) = &self.data_table else {
            return;
        };
        let mut rows = vec![(
            format!(
                "▦ {} · {} column(s) · {} row(s)",
                self.data_table_source,
                table.headers.len(),
                table.rows.len()
            ),
            "desktop Data panel paints the grid; SQL/sort/export in palette".into(),
            String::new(),
        )];
        rows.push((table.headers.join(" │ "), "header".into(), String::new()));
        for row in table.rows.iter().take(200) {
            rows.push((row.join(" │ "), String::new(), String::new()));
        }
        self.open_list(ListKind::DataGrid, rows);
    }

    /// UE-350: upload the current remote-cache file back to its host.
    pub(in crate::app) fn remote_save_back(&mut self) {
        let Some(path) = self.editor().and_then(|e| e.doc.path.clone()) else {
            self.toast(
                "Open a remote file first (Remote: Browse Files)",
                ToastKind::Info,
            );
            return;
        };
        let Some((alias, remote_path)) = self.remote_origins.get(&path).cloned() else {
            self.toast(
                "Current file has no remote origin — open it via Remote: Browse Files",
                ToastKind::Info,
            );
            return;
        };
        // Save locally first so the upload carries the latest buffer.
        let (saved, errors, _) = self.save_dirty_documents();
        if !errors.is_empty() {
            self.toast(
                format!("Save before upload failed: {}", errors.join("; ")),
                ToastKind::Error,
            );
            return;
        }
        let _ = saved;
        let host = self.remote_resolve(&alias);
        let options = crate::core::remote::SshOptions::default();
        let argv = crate::core::remote::write_file_plan(
            &host,
            &options,
            &path.display().to_string(),
            &remote_path,
        );
        self.toast(
            format!("Uploading to {alias}:{remote_path} …"),
            ToastKind::Info,
        );
        self.job_runner
            .submit(format!("remote-upload:{alias}:{remote_path}"), move || {
                run_argv_capture(&argv)?;
                Ok(format!("Uploaded to {alias}:{remote_path}"))
            });
    }

    pub(in crate::app) fn current_notebook(&self) -> Option<crate::core::notebook::Notebook> {
        let text = self.editor()?.doc.rope.to_string();
        crate::core::notebook::parse_notebook(&text).ok()
    }

    pub(in crate::app) fn notebook_cells(&mut self) {
        let Some(nb) = self.current_notebook() else {
            self.toast("Open a .ipynb notebook first", ToastKind::Info);
            return;
        };
        let mut rows = vec![(
            format!("📓 {}", nb.metadata.summary()),
            nb.stats().summary(),
            String::new(),
        )];
        for row in nb.render_rows(80) {
            rows.push((
                row.render_line(),
                "Enter runs code cells in the kernel (copies markdown)".to_string(),
                row.index.to_string(),
            ));
        }
        self.open_list(ListKind::Notebook, rows);
    }

    pub(in crate::app) fn notebook_export_list(&mut self) {
        if self.current_notebook().is_none() {
            self.toast("Open a .ipynb notebook first", ToastKind::Info);
            return;
        }
        self.open_list(
            ListKind::NotebookExport,
            vec![
                (
                    "Export as Python script (copied)".to_string(),
                    "# %% cell markers".to_string(),
                    "script".to_string(),
                ),
                (
                    "Export as Markdown (copied)".to_string(),
                    "cells + outputs".to_string(),
                    "markdown".to_string(),
                ),
                (
                    "Export as JSON (copied)".to_string(),
                    "nbformat 4 round-trip".to_string(),
                    "json".to_string(),
                ),
            ],
        );
    }

    pub(in crate::app) fn extensions_scan(&mut self) {
        let mut dirs = vec![
            self.explorer.root.join(".termed/extensions"),
            crate::config::config_dir().join("extensions"),
        ];
        dirs.dedup();
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                for name in ["extension.json", "package.json"] {
                    let path = entry.path().join(name);
                    if let Ok(text) = std::fs::read_to_string(&path)
                        && let Ok(manifest) = crate::core::extensions::parse_manifest(&text)
                    {
                        let issues = crate::core::extensions::validate_manifest(&manifest, None);
                        if crate::core::extensions::is_installable(&issues) {
                            self.extension_registry
                                .install(manifest, path.display().to_string());
                        }
                    }
                }
            }
        }
    }

    pub(in crate::app) fn extensions_list(&mut self) {
        self.extensions_scan();
        let conflicts = crate::core::extensions::detect_conflicts(&self.extension_registry);
        let mut rows = vec![(
            format!(
                "🧩 {} extension(s), {} conflict(s)",
                self.extension_registry.len(),
                conflicts.len()
            ),
            "Enter toggles enabled".to_string(),
            String::new(),
        )];
        for entry in self.extension_registry.entries() {
            let m = &entry.manifest;
            rows.push((
                format!(
                    "{} {} v{}",
                    if entry.enabled { "●" } else { "○" },
                    m.id(),
                    m.version
                ),
                format!(
                    "{} command(s) · {}",
                    m.contributes.commands.len(),
                    entry.source
                ),
                m.id(),
            ));
        }
        if self.extension_registry.is_empty() {
            rows.push((
                "No extensions found".to_string(),
                "Put extension.json manifests in .termed/extensions/<name>/".to_string(),
                String::new(),
            ));
        }
        self.open_list(ListKind::Extensions, rows);
    }

    pub(in crate::app) fn extension_commands_list(&mut self) {
        self.extensions_scan();
        let mut rows = Vec::new();
        for (ext_id, cmd) in self.extension_registry.enabled_commands() {
            rows.push((
                cmd.title.clone(),
                format!("{ext_id} · {}", cmd.id),
                format!("{ext_id}\t{}", cmd.id),
            ));
        }
        if rows.is_empty() {
            rows.push((
                "No contributed commands".to_string(),
                "Install an extension with contributes.commands".to_string(),
                String::new(),
            ));
        }
        self.open_list(ListKind::ExtensionCommands, rows);
    }

    pub(in crate::app) fn remote_hosts_list(&mut self) {
        let config_path = dirs_home().join(".ssh/config");
        let text = std::fs::read_to_string(&config_path).unwrap_or_default();
        let config = crate::core::remote::parse_ssh_config(&text).unwrap_or_default();
        let mut rows = vec![(
            format!("🌐 {} SSH host(s)", config.known_aliases().len()),
            config_path.display().to_string(),
            String::new(),
        )];
        for alias in config.known_aliases() {
            let host = config.resolve(&alias);
            rows.push((
                alias.clone(),
                format!(
                    "{}@{}:{} — Enter opens SSH in terminal",
                    host.user.as_deref().unwrap_or(""),
                    host.host_name,
                    host.port
                ),
                alias,
            ));
        }
        self.open_list(ListKind::Remote, rows);
    }

    pub(crate) fn remote_connect_target(&mut self, target: &str) {
        let target = target.trim();
        if target.is_empty() {
            return;
        }
        let config_path = dirs_home().join(".ssh/config");
        let text = std::fs::read_to_string(&config_path).unwrap_or_default();
        let config = crate::core::remote::parse_ssh_config(&text).unwrap_or_default();
        let host = if let Ok(uri) = crate::core::remote::RemoteUri::parse(target) {
            let mut resolved = config.resolve(&uri.host);
            if uri.user.is_some() {
                resolved.user = uri.user.clone();
            }
            if let Some(port) = uri.port {
                resolved.port = port;
            }
            resolved
        } else {
            config.resolve(target)
        };
        let options = crate::core::remote::SshOptions {
            batch_mode: false,
            allocate_tty: true,
            ..Default::default()
        };
        let argv = crate::core::remote::ssh_argv(&host, &options, &[]);
        self.run_argv_in_terminal(&argv);
        self.toast(format!("SSH → {}", host.destination()), ToastKind::Info);
    }

    pub(in crate::app) fn collab_panel(&mut self) {
        let rel = self.rel_current_file();
        let now = now_ms();
        let rows = crate::core::collab::render_collab_panel(
            &self.collab_presence,
            &self.collab_threads,
            rel.as_deref(),
            now,
        );
        let mut list: Vec<(String, String, String)> = Vec::new();
        if let Some(transport) = &self.collab_socket {
            list.push((
                format!(
                    "🔌 socket session: {} peer connection(s){}",
                    transport.peer_count(),
                    transport
                        .local_addr()
                        .map(|a| format!(", hosting at {a}"))
                        .unwrap_or_default()
                ),
                "presence + threads sync over socket; directory sync still available".to_string(),
                String::new(),
            ));
        }
        list.extend(
            rows.into_iter()
                .map(|r| (r, String::new(), String::new())),
        );
        if list.is_empty() {
            list.push((
                "No peers or comment threads yet".to_string(),
                "Collaboration: Comment on Selection adds a thread".to_string(),
                String::new(),
            ));
        }
        self.open_list(ListKind::Collab, list);
    }

    pub(crate) fn collab_comment_add(&mut self, body: &str) {
        let body = body.trim();
        if body.is_empty() {
            return;
        }
        let rel = self.rel_current_file().unwrap_or_default();
        let (start, end) = self
            .editor()
            .map(|e| {
                let (a, _) = e.doc.pos(e.sel.start());
                let (b, _) = e.doc.pos(e.sel.end());
                (a, b)
            })
            .unwrap_or((0, 0));
        let id = self
            .collab_threads
            .create(rel, start, end, "me", body, now_ms());
        self.toast(format!("Comment thread #{id} added"), ToastKind::Success);
        self.collab_socket_broadcast();
        self.collab_panel();
    }

    pub(in crate::app) fn http_environments_list(&mut self) {
        let root = self.explorer.root.clone();
        let mut rows = Vec::new();
        for rel in [".env", "http-client.env.json", ".termed/http-env.json"] {
            let path = root.join(rel);
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            if rel.ends_with(".json") {
                if let Ok(envs) = crate::core::http_env::parse_json_envs(&text) {
                    for env in envs {
                        rows.push((
                            format!("🌐 {} ({rel})", env.name),
                            format!("{} variable(s) — Enter selects", env.vars.len()),
                            env.name.clone(),
                        ));
                    }
                }
            } else if let Ok(env) = crate::core::http_env::parse_dotenv("default", &text) {
                rows.push((
                    format!("🌐 default ({rel})"),
                    format!("{} variable(s) — Enter selects", env.vars.len()),
                    "default".to_string(),
                ));
            }
        }
        if rows.is_empty() {
            rows.push((
                "No HTTP environments found".to_string(),
                "Add .env or http-client.env.json to the workspace".to_string(),
                String::new(),
            ));
        }
        self.open_list(ListKind::HttpEnv, rows);
    }

    pub(in crate::app) fn http_history_list(&mut self) {
        let stats = self.http_history.stats();
        let mut rows = vec![(
            format!(
                "🌐 {} response(s) · {} ok · avg {}ms",
                stats.total, stats.success, stats.avg_latency_ms
            ),
            "Enter copies the response".to_string(),
            String::new(),
        )];
        for (i, resp) in self.http_history.iter_newest().enumerate() {
            rows.push((resp.summary(), resp.url.clone(), i.to_string()));
        }
        self.open_list(ListKind::HttpHistory, rows);
    }

    pub(crate) fn http_assertions_run(&mut self, spec: &str) {
        let Some(resp) = self.http_history.latest().cloned() else {
            self.toast("Run an HTTP request first", ToastKind::Info);
            return;
        };
        match crate::core::http_env::parse_assertions(spec) {
            Ok(assertions) => {
                let results = crate::core::http_env::evaluate_all(&assertions, &resp);
                let (passed, total) = crate::core::http_env::assertion_score(&results);
                let mut rows = vec![(
                    format!("✓ {passed}/{total} assertions passed"),
                    resp.summary(),
                    String::new(),
                )];
                for r in results {
                    rows.push((
                        format!("{} {}", if r.passed { "✓" } else { "✗" }, r.assertion),
                        r.detail,
                        String::new(),
                    ));
                }
                self.open_list(ListKind::Info, rows);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    pub(in crate::app) fn ensure_workspace_index(&mut self) {
        // UE-342: first build runs on the job runner; callers that
        // need the index immediately get a toast and retry on the
        // next invocation (poll_jobs installs the finished index).
        if self.workspace_index.is_none() && !self.index_building {
            let files = self.cached_project_files(20_000).to_vec();
            let root = self.explorer.root.clone();
            self.index_building = true;
            self.toast("Building workspace index in background…", ToastKind::Info);
            self.job_runner.submit("index-build", move || {
                let ix = crate::core::workspace_index::WorkspaceIndex::build(&root, &files);
                // UE-270/342: stamps ride the payload so the first
                // incremental refresh does not rescan everything.
                Ok(ix.serialize_job_payload())
            });
        }
    }

    pub(in crate::app) fn workspace_symbol_list(&mut self) {
        self.ensure_workspace_index();
        let Some(ix) = &self.workspace_index else {
            return;
        };
        if ix.entries.is_empty() {
            self.toast("Workspace index found no symbols", ToastKind::Info);
            return;
        }
        let rows = ix
            .search("", 2000)
            .into_iter()
            .map(|e| {
                (
                    format!("{}  {}:{} — {}", e.name, e.path, e.line + 1, e.kind),
                    e.signature.clone(),
                    format!("{}\t{}", e.path, e.line),
                )
            })
            .collect();
        self.open_list(ListKind::Symbols, rows);
    }

    /// Answer a plugin's request. Anything unrecognized returns `null` so a
    /// newer plugin degrades instead of hanging.
    pub(in crate::app) fn plugin_call(&mut self, method: &str, params: &Value) -> Value {
        match method {
            "editor.text" => match self.editor() {
                Some(e) => json!(e.doc.rope.to_string()),
                None => Value::Null,
            },
            // A plugin renders something the editor cannot (Markdown, a
            // report) and shows it read-only in a new tab. `title` names it;
            // the text is never written over the source buffer.
            "editor.preview" => {
                let text = params
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let title = params
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("Preview")
                    .to_string();
                let mut doc = crate::document::Document::from_text(&text, None);
                doc.preview = Some(crate::document::Preview::Text(text));
                let mut editor = Editor::new(doc);
                editor.doc.name_override = Some(title);
                self.editors.push(editor);
                self.active = self.editors.len() - 1;
                self.focus = Focus::Editor;
                Value::Null
            }
            "editor.path" => match self.editor().and_then(|e| e.doc.path.clone()) {
                Some(p) => json!(p.to_string_lossy()),
                None => Value::Null,
            },
            "editor.selection" => match self.editor() {
                Some(e) => json!(e.selected_text()),
                None => Value::Null,
            },
            "editor.insert" => {
                if let Some(text) = params.get("text").and_then(Value::as_str)
                    && let Some(e) = self.editor_mut()
                {
                    e.insert_text(text);
                    e.scroll_into_view();
                }
                Value::Null
            }
            "editor.replace" => {
                if let Some(text) = params.get("text").and_then(Value::as_str)
                    && let Some(e) = self.editor_mut()
                {
                    e.replace_document(text);
                }
                Value::Null
            }
            "editor.open" => {
                if let Some(path) = params.get("path").and_then(Value::as_str) {
                    let p = Path::new(path);
                    self.open_file(&if p.is_absolute() {
                        p.to_path_buf()
                    } else {
                        self.explorer.root.join(p)
                    });
                    if let Some(line) = params.get("line").and_then(Value::as_u64)
                        && let Some(e) = self.editor_mut()
                    {
                        let line = (line as usize).saturating_sub(1);
                        let at = e.doc.idx(line, 0);
                        e.sel = Selection::caret(at);
                        e.center_on_cursor();
                        e.scroll_into_view();
                    }
                }
                Value::Null
            }
            "project.root" => json!(self.explorer.root.to_string_lossy()),
            "project.files" => {
                let limit = params
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(20_000) as usize;
                let files = explorer::project_files(&self.explorer.root, limit);
                json!(files)
            }
            "ui.toast" => {
                let message = params
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let kind = match params.get("kind").and_then(Value::as_str) {
                    Some("error") => ToastKind::Error,
                    Some("success") | Some("ok") => ToastKind::Success,
                    _ => ToastKind::Info,
                };
                if !message.is_empty() {
                    self.toast(message, kind);
                }
                Value::Null
            }
            _ => Value::Null,
        }
    }

    /// Drain plugin messages and answer their requests. Returns true when
    /// anything happened (the caller redraws).
    pub fn pump_plugins(&mut self) -> bool {
        let msgs = self.plugins.pump();
        if msgs.is_empty() {
            return false;
        }
        for msg in msgs {
            match msg {
                plugin::Msg::Request {
                    plugin,
                    id,
                    method,
                    params,
                } => {
                    let context = self.plugin_context(plugin);
                    let ai_call = self.automation.plugins.values().find(|c| c.pi == plugin);
                    let expects_buffer =
                        ai_call.is_some_and(|c| c.file.is_some() || c.untitled.is_some());
                    if method.starts_with("editor.") && ai_call.is_some() && context.is_none() {
                        if expects_buffer {
                            self.plugins.stop(plugin);
                            self.plugin_exited(plugin);
                        } else if let Some(id) = id {
                            self.plugins.reply(plugin, id, Value::Null);
                        }
                        continue;
                    }
                    let (active, focus) = (self.active, self.focus);
                    if let Some(index) = context {
                        self.active = index;
                    }
                    if method == "ui.toast"
                        && let Some(text) = params.get("message").and_then(Value::as_str)
                    {
                        for call in self
                            .automation
                            .plugins
                            .values_mut()
                            .filter(|c| c.pi == plugin)
                        {
                            if call.messages.len() < 20 {
                                call.messages.push(text.chars().take(2000).collect());
                            }
                            if params.get("kind").and_then(Value::as_str) == Some("error") {
                                call.error = Some(text.chars().take(2000).collect());
                            }
                        }
                    }
                    let result = self.plugin_call(&method, &params);
                    if context.is_some() {
                        self.active = active.min(self.editors.len().saturating_sub(1));
                        self.focus = focus;
                    }
                    if let Some(id) = id {
                        self.plugins.reply(plugin, id, result);
                    }
                }
                plugin::Msg::Response { plugin, id, result } => {
                    self.plugin_finished(plugin, id, result)
                }
                plugin::Msg::Exited { plugin, code } => {
                    self.plugin_exited(plugin);
                    if let Some(0) | None = code {
                        continue;
                    }
                    let name = self
                        .plugins
                        .plugins
                        .get(plugin)
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| "plugin".to_string());
                    self.toast(
                        format!("{name} stopped unexpectedly ({}).", code.unwrap_or(-1)),
                        ToastKind::Error,
                    );
                }
                plugin::Msg::Junk { .. } => {}
            }
        }
        true
    }

    pub(in crate::app) fn session_path(&self) -> PathBuf {
        crate::config::config_dir().join("session.json")
    }

    /// Crash-safe session save: write temp + rename.
    pub(crate) fn save_session(&self) {
        if !self.preferences.editor.restore_session {
            return;
        }
        let files: Vec<Value> = self
            .editors
            .iter()
            .filter_map(|e| {
                let path = e.doc.path.as_ref()?;
                let (line, col) = e.cursor();
                Some(json!({
                    "path": path.to_string_lossy(),
                    "line": line,
                    "col": col,
                    "scroll": e.scroll_line,
                }))
            })
            .collect();
        // UE-61..UE-65: bookmarks, recent files, command frecency,
        // view toggles and reduced-motion/zoom ride along in the same
        // crash-safe session file (they were session-only before).
        let bookmarks: Vec<Value> = self
            .bookmarks
            .iter()
            .take(512)
            .map(|(path, line)| json!({ "path": path.to_string_lossy(), "line": line }))
            .collect();
        let usage: serde_json::Map<String, Value> = self
            .command_usage
            .iter()
            .map(|(id, n)| (id.to_string(), json!(n)))
            .collect();
        let body = json!({
            "root": self.explorer.root.to_string_lossy(),
            "active": self.active,
            "files": files,
            "bookmarks": bookmarks,
            "recent_files": self.recent_files,
            "ai_pick_history": self.ai_pick_history.pairs(),
            "command_usage": usage,
            "view": {
                "cursor_line_highlight": self.cursor_line_highlight,
                "relative_line_numbers": self.relative_line_numbers,
                "bracket_pair_highlight": self.bracket_pair_highlight,
                "reduced_motion": self.reduced_motion,
                "zoom": self.zoom,
            },
        });
        let path = self.session_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, body.to_string()).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    pub(crate) fn restore_session(&mut self) {
        if !self.preferences.editor.restore_session {
            return;
        }
        let Ok(text) = std::fs::read_to_string(self.session_path()) else {
            return;
        };
        let Ok(body) = serde_json::from_str::<Value>(&text) else {
            return;
        };
        if body["root"].as_str() != Some(self.explorer.root.to_string_lossy().as_ref()) {
            return;
        }
        // UE-61..UE-65 state restores even when files were named on the
        // command line; only the open-file list is skipped then.
        if let Some(items) = body["bookmarks"].as_array() {
            self.bookmarks = items
                .iter()
                .take(512)
                .filter_map(|b| {
                    Some((
                        PathBuf::from(b["path"].as_str()?),
                        b["line"].as_u64().unwrap_or(0) as usize,
                    ))
                })
                .collect();
        }
        if let Some(items) = body["recent_files"].as_array() {
            // Files opened this launch stay first; saved recents follow.
            let mut merged = self.recent_files.clone();
            for item in items.iter().filter_map(Value::as_str) {
                if !merged.iter().any(|f| f == item) {
                    merged.push(item.to_owned());
                }
            }
            merged.truncate(20);
            self.recent_files = merged;
        }
        if let Some(usage) = body["command_usage"].as_object() {
            for (id, n) in usage {
                // Keys must be the registry's &'static str ids; unknown
                // ids (removed commands) are dropped, never leaked.
                if let Some(cmd) = crate::core::registry::ALL_COMMANDS
                    .iter()
                    .find(|c| crate::core::registry::command_id(**c) == id.as_str())
                {
                    self.command_usage.insert(
                        crate::core::registry::command_id(*cmd),
                        n.as_u64().unwrap_or(0).min(u64::from(u32::MAX)) as u32,
                    );
                }
            }
        }
        if let Some(items) = body["ai_pick_history"].as_array() {
            self.ai_pick_history =
                crate::core::ai_menu::PickHistory::from_pairs(items.iter().filter_map(|it| {
                    Some((
                        it[0].as_str()?.to_string(),
                        it[1].as_u64().unwrap_or(0).min(u64::from(u32::MAX)) as u32,
                    ))
                }));
        }
        let view = &body["view"];
        if let Some(v) = view["cursor_line_highlight"].as_bool() {
            self.cursor_line_highlight = v;
        }
        if let Some(v) = view["relative_line_numbers"].as_bool() {
            self.relative_line_numbers = v;
        }
        if let Some(v) = view["bracket_pair_highlight"].as_bool() {
            self.bracket_pair_highlight = v;
        }
        if let Some(v) = view["reduced_motion"].as_bool() {
            self.reduced_motion = v;
        }
        if let Some(v) = view["zoom"].as_f64() {
            self.zoom = (v as f32).clamp(0.5, 2.5);
        }
        if !self.editors.is_empty() {
            return;
        }
        let Some(files) = body["files"].as_array() else {
            return;
        };
        for file in files.iter().take(32) {
            let Some(path) = file["path"].as_str() else {
                continue;
            };
            let path = PathBuf::from(path);
            if !path.exists() {
                continue;
            }
            self.open_file(&path);
            if let Some(e) = self.editor_mut() {
                let line = file["line"].as_u64().unwrap_or(0) as usize;
                let col = file["col"].as_u64().unwrap_or(0) as usize;
                let at = e
                    .doc
                    .idx(line.min(e.doc.len_lines().saturating_sub(1)), col);
                e.sel = Selection::caret(at);
                e.scroll_line = file["scroll"].as_u64().unwrap_or(0) as usize;
            }
        }
        if let Some(active) = body["active"].as_u64()
            && !self.editors.is_empty()
        {
            self.active = (active as usize).min(self.editors.len() - 1);
        }
    }
}
