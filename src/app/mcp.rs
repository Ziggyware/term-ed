//! App methods: mcp (split from app.rs by cohesion).

use super::*;

impl App {
    /// UE-357: rebuild the MCP hub view from autodiscovered configs.
    pub(in crate::app) fn mcp_hub_refresh(&mut self) {
        use crate::core::mcp_hub::{McpServerView, ServerStatus, Transport};
        let discovery = crate::autodiscover::cached(&self.explorer.root);
        let mut hub = crate::core::mcp_hub::Hub::default();
        for entry in &discovery.mcp_servers {
            let name = entry
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("mcp")
                .to_string();
            let transport = if let Some(url) = entry.get("url").and_then(|v| v.as_str()) {
                Transport::Http {
                    url: url.to_string(),
                }
            } else {
                Transport::Stdio {
                    command: entry
                        .get("command")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string(),
                }
            };
            let mut server = McpServerView::new(name, transport);
            server.status = ServerStatus::Unknown;
            server.env_keys = entry
                .get("env_keys")
                .and_then(|v| v.as_array())
                .map(|keys| {
                    keys.iter()
                        .filter_map(|k| k.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            // Preserve enable/disable choices across refreshes.
            if let Some(old) = self.mcp_hub_view.server(&server.name) {
                server.enabled = old.enabled;
                server.disabled_tools = old.disabled_tools.clone();
                server.tools = old.tools.clone();
                server.resources = old.resources.clone();
                server.prompts = old.prompts.clone();
                server.status = old.status.clone();
            }
            hub.add_server(server);
        }
        // UE-357: persisted per-server policy joins discovery —
        // a server/tool disabled in settings stays disabled here.
        // Union with in-session toggles (preserved above) so a
        // palette toggle is never silently undone by a refresh;
        // re-enabling a settings-disabled server happens in
        // settings (desktop MCP panel), which owns the config.
        let cfg = &self.preferences.agent.ai.mcp;
        for server in &mut hub.servers {
            if !cfg.server_enabled(&server.name) {
                server.enabled = false;
            }
            for tool in &cfg.server(&server.name).disabled_tools {
                if !server.disabled_tools.contains(tool) {
                    server.disabled_tools.push(tool.clone());
                }
            }
            if !server.enabled && matches!(server.status, ServerStatus::Unknown) {
                server.status = ServerStatus::Disabled;
            }
        }
        self.mcp_hub_view = hub;
    }

    pub(in crate::app) fn mcp_hub_list(&mut self) {
        // UE-357 live: discovered servers + persisted policy +
        // last-advertised inventory from the schema baseline.
        self.mcp_hub_refresh();
        let root = self.explorer.root.clone();
        let seed_lines =
            crate::core::ai_live_r39_mcp::seed_hub_from_baseline(&mut self.mcp_hub_view, &root);
        let cfg = self.preferences.agent.ai.mcp.clone();
        let mut rows = vec![(
            format!("🔌 {}", self.mcp_hub_view.health_summary()),
            "Enter toggles server/tool; tools join agent surface permission-gated".into(),
            String::new(),
        )];
        for line in self.mcp_hub_view.summary_lines() {
            rows.push((line, String::new(), String::new()));
        }
        for line in seed_lines {
            rows.push((line, String::new(), String::new()));
        }
        for line in crate::core::ai_live_r39_mcp::hub_policy_lines(&self.mcp_hub_view, &cfg) {
            rows.push((line, String::new(), String::new()));
        }
        for server in &self.mcp_hub_view.servers {
            rows.push((
                format!(
                    "{} {} — {}",
                    if server.enabled { "●" } else { "○" },
                    server.name,
                    server.status.label()
                ),
                format!(
                    "{} · {} tool(s), {} resource(s), {} prompt(s) · env keys (names only): {}",
                    server.transport.label(),
                    server.tools.len(),
                    server.resources.len(),
                    server.prompts.len(),
                    if server.env_keys.is_empty() {
                        "none".to_string()
                    } else {
                        server.env_keys.join(", ")
                    }
                ),
                server.name.clone(),
            ));
            for tool in &server.tools {
                let namespaced = server.namespaced_tool(&tool.name);
                rows.push((
                    format!(
                        "  {} {namespaced}",
                        if server.tool_enabled(&tool.name) {
                            "●"
                        } else {
                            "○"
                        }
                    ),
                    tool.description.clone(),
                    namespaced,
                ));
            }
        }
        if self.mcp_hub_view.servers.is_empty() {
            rows.push((
                "No MCP servers discovered (.mcp.json / Cursor / VS Code / Zed / Claude configs)"
                    .into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::McpServers, rows);
    }

    pub(in crate::app) fn mcp_prompts_list(&mut self) {
        self.mcp_hub_refresh();
        // Menu entries carry the composer insert text; argument
        // validation names exactly what a bare invocation still owes.
        let entries = self.mcp_hub_view.prompt_menu_entries();
        let mut rows = vec![(
            format!("💬 {} MCP prompt command(s)", entries.len()),
            "Enter stages /mcp:server:prompt in agent input".into(),
            String::new(),
        )];
        for entry in &entries {
            let owed = self
                .mcp_hub_view
                .server(&entry.server)
                .and_then(|s| s.prompts.iter().find(|p| p.name == entry.prompt))
                .map(
                    |prompt| match crate::core::mcp_hub::validate_prompt_args(prompt, &[]) {
                        Ok(()) => "ready: no required arguments".to_string(),
                        Err(e) => e,
                    },
                )
                .unwrap_or_default();
            rows.push((
                format!("/{} — {}", entry.slug, entry.title),
                format!("{} · {owed}", entry.insert_text),
                entry.slug.clone(),
            ));
        }
        if entries.is_empty() {
            rows.push((
                "No server prompts yet — prompts appear after a server connects".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::McpPrompts, rows);
    }

    pub(in crate::app) fn mcp_resources_list(&mut self) {
        self.mcp_hub_refresh();
        let mentions = self.mcp_hub_view.resource_mentions();
        let mut rows = vec![(
            format!("📎 {} MCP resource(s)", mentions.len()),
            "Enter copies the @-mention for agent context".into(),
            String::new(),
        )];
        for mention in &mentions {
            rows.push((mention.clone(), String::new(), mention.clone()));
        }
        if mentions.is_empty() {
            rows.push((
                "No server resources yet — resources appear after a server connects".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::McpResources, rows);
    }

    pub(in crate::app) fn mcp_sampling_list(&mut self) {
        // UE-359 live: policy from persisted McpConfig (the old
        // panel read an unseeded SamplingPolicy::default over an
        // unrefreshed hub — always $0.00, no servers), spend from
        // the persisted sampling ledger + in-memory spend.
        self.mcp_hub_refresh();
        let root = self.explorer.root.clone();
        let cfg = self.preferences.agent.ai.mcp.clone();
        let spent = self.mcp_sampling.spent.clone();
        let lines = crate::core::ai_live_r39_mcp::sampling_gate_lines(
            &root,
            &self.mcp_hub_view,
            &cfg,
            &spent,
        );
        let mut rows = vec![(
            "🎲 MCP sampling policy gate".to_string(),
            "servers request completions only through this gate".into(),
            String::new(),
        )];
        for line in lines {
            rows.push((line, String::new(), String::new()));
        }
        self.open_list(ListKind::Info, rows);
    }

    pub(in crate::app) fn mcp_sampling_authority_list(&mut self) {
        // UE-387: compose the gate against current policy; no request sent.
        let mut gate = crate::mcp::authority::AuthorityGate::default();
        let input = crate::mcp::authority::SamplingGateInput {
            server: "(probe)".into(),
            model: String::new(),
            est_tokens: 0,
            est_cents: 0,
            approved: false,
            // Live state, not a constant: the worker installs the
            // provider when a model is configured; sampling budget
            // 0 means the gate refuses regardless.
            provider_installed: !self.preferences.agent.model.is_empty()
                || self.preferences.agent.provider == "local",
        };
        let ledger = crate::core::mcp_hub::SamplingLedger::default();
        let decision = gate.authorize_sampling(&input, &self.mcp_sampling, &ledger);
        let mut lines = decision.lines();
        lines.push("probe only — real sampling requests route through this same gate".into());
        self.open_ai_lines(
            "🛡 MCP sampling through the Authority Lattice (RP-06)",
            "approval + budget + ceiling composed; every decision logged",
            lines,
        );
    }

    pub(in crate::app) fn mcp_roots_elicitation_list(&mut self) {
        // UE-388
        let root = self.explorer.root.display().to_string();
        let mut lines = Vec::new();
        match crate::core::mcp_hub::WorkspaceRoot::from_path(
            &root,
            "workspace",
            crate::core::mcp_hub::RootProvenance::Workspace,
            true,
        ) {
            Ok(ws_root) => match crate::core::mcp_hub::RootsSurface::new(vec![ws_root]) {
                Ok(surface) => lines.extend(surface.lines()),
                Err(e) => lines.push(format!("roots surface error: {e}")),
            },
            Err(e) => lines.push(format!("workspace root rejected: {e}")),
        }
        lines.push("elicitation forms render natively; submissions validate before reply".into());
        self.open_ai_lines(
            "🌱 MCP roots and elicitation (RP-06)",
            "provenance-labelled roots; typed form fields",
            lines,
        );
    }

    pub(in crate::app) fn mcp_server_catalog_list(&mut self) {
        // UE-389: catalog only; no token secret is minted or shown here.
        let catalog = crate::mcp::server::ServerToolCatalog::standard(false, false);
        let mut lines = catalog.lines();
        lines.push("write/exec tools disabled by default; scoped tokens gate every call".into());
        self.open_ai_lines(
            "🔌 term-ed as MCP server — tool catalog",
            "authority-classified; token secrets never rendered",
            lines,
        );
    }

    pub(in crate::app) fn mcp_reconnect_health_list(&mut self) {
        // UE-390
        let machine = crate::mcp::client::ReconnectStateMachine::new(
            crate::mcp::client::BackoffPolicy::default(),
            3,
            30_000,
        );
        let mut lines = machine.lines();
        lines.extend(crate::mcp::client::BackoffPolicy::default().lines());
        self.open_ai_lines(
            "💓 MCP reconnect — backoff and circuit breaker",
            "health from success ratio and latency, not hope",
            lines,
        );
    }

    pub(in crate::app) fn mcp_cache_idempotency_list(&mut self) {
        // UE-409 live: per advertised tool, effect from the authority
        // classifier over the discovered hub inventory.
        self.mcp_hub_refresh();
        self.open_ai_lines(
            "♻ MCP cache and idempotency planner",
            "writes never replay; reads cache only when deterministic",
            crate::core::ai_live_mcp::cache_plan_lines(&self.mcp_hub_view),
        );
    }

    pub(in crate::app) fn mcp_capability_matrix_list(&mut self) {
        // UE-410 live: server column from advertised inventory,
        // sampling row from the configured budget.
        self.mcp_hub_refresh();
        let budget = self.preferences.agent.ai.mcp.sampling_budget_cents;
        self.open_ai_lines(
            "🧩 MCP capability negotiation",
            "downgrades named, never silent feature loss",
            crate::core::ai_live_mcp::capability_matrix_lines(&self.mcp_hub_view, budget),
        );
    }

    pub(in crate::app) fn mcp_resource_subscriptions_list(&mut self) {
        // UE-411 live: advertised resources; byte sizes only from real
        // local-file metadata, unknown sizes deferred by name.
        self.mcp_hub_refresh();
        self.open_ai_lines(
            "📡 MCP resource subscriptions",
            "subscribe only to what is in active context",
            crate::core::ai_live_mcp::subscription_lines(&self.mcp_hub_view),
        );
    }

    pub(in crate::app) fn mcp_schema_drift_list(&mut self) {
        // UE-429 live: current advertised schemas vs the persisted
        // baseline under .termed/; first run establishes it.
        use crate::core::ai_live_mcp as live;
        self.mcp_hub_refresh();
        let root = self.explorer.root.clone();
        let current = live::current_baseline_tools(&self.mcp_hub_view);
        let mut lines = Vec::new();
        match live::read_baseline(&root) {
            live::BaselineState::Missing => {
                if current.is_empty() {
                    lines.push(
                        "schema drift: no baseline and no advertised tools yet —                          baseline is established on first run with a connected server"
                            .into(),
                    );
                } else {
                    match live::rotate_baseline(&root, &current) {
                        Ok(outcome) => lines.push(format!(
                            "first run: baseline established at {} ({} tool(s),                              checksum {}); drift detection armed from here",
                            outcome.path.display(),
                            outcome.tool_count,
                            outcome.checksum_after
                        )),
                        Err(e) => lines.push(format!("baseline establish failed: {e}")),
                    }
                }
            }
            live::BaselineState::Corrupt { reason, size_bytes } => {
                lines.push(format!(
                    "! persisted baseline at {} is corrupt ({reason}, {size_bytes} B) —                      drift cannot be judged; run baseline rotation (UE-489) to                      quarantine it as evidence and re-baseline",
                    live::baseline_path(&root).display()
                ));
            }
            live::BaselineState::Present {
                tools,
                age_secs,
                checksum,
                ..
            } => {
                lines.push(format!(
                    "baseline: {} tool(s), age {age_secs}s, checksum {checksum} ({})",
                    tools.len(),
                    live::baseline_path(&root).display()
                ));
                lines.extend(crate::core::ai_orchestration::schema_drift(
                    &live::schemas_as_drift_map(&tools),
                    &live::schemas_as_drift_map(&current),
                ));
            }
        }
        self.open_ai_lines(
            "🧩 MCP schema drift detector",
            "breaking changes require fresh authority approval",
            lines,
        );
    }

    pub(in crate::app) fn mcp_elicitation_form_list(&mut self) {
        // UE-430 live: fields derived from advertised prompt
        // arguments; no invented fields, secret names masked by kind.
        self.mcp_hub_refresh();
        let fields = crate::core::ai_live_mcp::elicitation_form_fields(&self.mcp_hub_view);
        let lines = if fields.is_empty() {
            vec![
                "elicitation form: no prompt arguments advertised yet — no fields to render"
                    .into(),
                "  fields derive from connected servers' prompt arguments; a real                  elicitation request renders its own typed fields here"
                    .into(),
            ]
        } else {
            let mut lines = crate::core::ai_orchestration::elicitation_lines(&fields);
            lines.push(
                "fields derived from advertised prompt arguments; values are empty                  until a server actually elicits them"
                    .into(),
            );
            lines
        };
        self.open_ai_lines(
            "📝 MCP elicitation form",
            "typed fields, validation, secrets masked everywhere",
            lines,
        );
    }

    pub(in crate::app) fn mcp_sampling_budget_list(&mut self) {
        // UE-431 live: spend from the persisted ledger, ceilings from
        // config (per-server sampling budget, AI token budget).
        use crate::core::ai_live_mcp as live;
        self.mcp_hub_refresh();
        let root = self.explorer.root.clone();
        let (entries, malformed) =
            live::read_sampling_entries(&live::sampling_ledger_path(&root), "router");
        let mcp_cfg = &self.preferences.agent.ai.mcp;
        let token_cap_cfg = self.preferences.agent.ai.budget.max_tokens;
        let mut servers: Vec<String> = self
            .mcp_hub_view
            .servers
            .iter()
            .map(|s| s.name.clone())
            .collect();
        for e in &entries {
            if !servers.contains(&e.server) {
                servers.push(e.server.clone());
            }
        }
        let mut lines = vec![format!(
            "sampling ledger: {} entr(ies) at {}{}",
            entries.len(),
            live::sampling_ledger_path(&root).display(),
            if malformed > 0 {
                format!(" ({malformed} malformed line(s) skipped)")
            } else {
                String::new()
            }
        )];
        if servers.is_empty() {
            lines.push("no MCP servers discovered and no ledger entries — governor idle".into());
        }
        for server in &servers {
            let tokens_used: u64 = entries
                .iter()
                .filter(|e| &e.server == server)
                .map(|e| e.tokens)
                .sum();
            let cents_used: u64 = entries
                .iter()
                .filter(|e| &e.server == server)
                .map(|e| e.cents)
                .sum();
            let cent_cap = mcp_cfg.sampling_budget_for(server);
            if cent_cap == 0 {
                lines.push(format!(
                    "DENIED {server}: sampling budget is 0c in config (sampling off);                      ledger spend so far {cents_used}c / {tokens_used} tokens"
                ));
                continue;
            }
            lines.push(crate::core::ai_orchestration::sampling_verdict(
                &crate::core::ai_orchestration::SamplingBudget {
                    server: server.clone(),
                    tokens_used,
                    // 0 in config means uncapped (settings label).
                    token_cap: if token_cap_cfg == 0 {
                        u64::MAX / 2
                    } else {
                        token_cap_cfg
                    },
                    cents_used: cents_used as f64,
                    cent_cap: cent_cap as f64,
                },
                0,
                0.0,
            ));
        }
        lines.push(format!(
            "headroom probe (0-token estimate); real requests are checked with their              own estimate, approval {} per config",
            if mcp_cfg.sampling_require_approval { "required" } else { "not required" }
        ));
        if token_cap_cfg == 0 {
            lines.push("token ceiling: uncapped in AI budget config (0 = uncapped)".into());
        }
        self.open_ai_lines(
            "💰 MCP sampling budget governor",
            "per-server token/cost ceilings, typed denials",
            lines,
        );
    }

    pub(in crate::app) fn mcp_schema_snapshot_list(&mut self) {
        // UE-449 live: encode/decode the real current schemas and
        // persist them as the baseline on disk.
        use crate::core::ai_live_mcp as live;
        self.mcp_hub_refresh();
        let root = self.explorer.root.clone();
        let current = live::current_baseline_tools(&self.mcp_hub_view);
        let baseline_before = match live::read_baseline(&root) {
            live::BaselineState::Present { tools, .. } => tools,
            _ => Vec::new(),
        };
        let mut lines = crate::core::ai_synthesis::schema_snapshot_lines(
            &live::baseline_to_tool_schemas(&baseline_before),
            &live::baseline_to_tool_schemas(&current),
        );
        if current.is_empty() {
            lines.push(
                "no advertised tools — snapshot not persisted (an empty baseline                  would mask real drift when a server connects)"
                    .into(),
            );
        } else {
            match live::rotate_baseline(&root, &current) {
                Ok(outcome) => lines.push(format!(
                    "persisted: {} ({} tool(s), checksum {}{})",
                    outcome.path.display(),
                    outcome.tool_count,
                    outcome.checksum_after,
                    if outcome.unchanged {
                        ", unchanged on disk"
                    } else {
                        ""
                    }
                )),
                Err(e) => lines.push(format!("persist failed: {e}")),
            }
        }
        self.open_ai_lines(
            "📸 MCP schema snapshot",
            "stored baseline arms breaking-drift detection across sessions",
            lines,
        );
    }

    pub(in crate::app) fn mcp_decision_replay_list(&mut self) {
        // UE-450 live: persisted decision log merged with the
        // in-memory lattice log, replayed under configured ceilings.
        use crate::core::ai_live_mcp as live;
        let root = self.explorer.root.clone();
        let (log, malformed) = live::read_decision_log(
            &live::decision_log_path(&root),
            &self.authority_lattice.decision_log,
        );
        let mut ceilings: Vec<String> = Vec::new();
        for cfg in self.preferences.agent.ai.mcp.servers.values() {
            let label = cfg.authority_ceiling.to_authority().label().to_string();
            if !ceilings.contains(&label) {
                ceilings.push(label);
            }
        }
        let mut lines = vec![format!(
            "decision log: {} decision(s) ({} in-memory lattice, rest from {}){}",
            log.len(),
            self.authority_lattice.decision_log.len(),
            live::decision_log_path(&root).display(),
            if malformed > 0 {
                format!("; {malformed} malformed line(s) skipped")
            } else {
                String::new()
            }
        )];
        if log.is_empty() {
            lines.push(
                "no authority decisions recorded yet — decisions append here as                  tool calls are authorized/denied; replay proves nothing until then"
                    .into(),
            );
        }
        if ceilings.is_empty() {
            lines.push(
                "no per-server ceiling configured; replaying under the config                  default ceiling 'execute'"
                    .into(),
            );
            ceilings.push("execute".into());
        }
        for ceiling in &ceilings {
            lines.extend(crate::core::ai_synthesis::decision_log_replay_lines(
                &log, ceiling,
            ));
        }
        self.open_ai_lines(
            "⏪ MCP decision-log replay",
            "proposed ceiling tested against what actually happened",
            lines,
        );
    }

    pub(in crate::app) fn mcp_sampling_model_route_list(&mut self) {
        // UE-451 live: policy from config allowlist, options from the
        // configured provider/model, budget headroom from the ledger.
        // Remote model prices are unknown and named as such — only
        // on-device local inference is priced (0c) honestly.
        use crate::core::ai_live_mcp as live;
        self.mcp_hub_refresh();
        let root = self.explorer.root.clone();
        let (entries, _malformed) =
            live::read_sampling_entries(&live::sampling_ledger_path(&root), "router");
        let agent = &self.preferences.agent;
        let mcp_cfg = &agent.ai.mcp;
        let local = matches!(agent.provider.as_str(), "local" | "onnx");
        let configured_model = if agent.model.trim().is_empty() {
            if local {
                "local-onnx".to_string()
            } else {
                "(provider default)".to_string()
            }
        } else {
            agent.model.clone()
        };
        let mut lines = Vec::new();
        if self.mcp_hub_view.servers.is_empty() {
            lines.push(
                "sampling model router: no MCP servers discovered — no server can                  request sampling yet"
                    .into(),
            );
        }
        for server in &self.mcp_hub_view.servers {
            let spent: u64 = entries
                .iter()
                .filter(|e| e.server == server.name)
                .map(|e| e.cents)
                .sum();
            let budget = mcp_cfg.sampling_budget_for(&server.name);
            let remaining = budget as f64 - spent as f64;
            let allowed: Vec<String> = if mcp_cfg.sampling_allowed_models.is_empty() {
                lines.push(format!(
                    "{}: model allowlist empty in config (= any model); routing to                      the configured {} model",
                    server.name,
                    if local { "local" } else { "provider" }
                ));
                vec![configured_model.clone()]
            } else {
                mcp_cfg.sampling_allowed_models.clone()
            };
            let options: Vec<crate::core::ai_synthesis::SamplingModelOption> = if local {
                vec![crate::core::ai_synthesis::SamplingModelOption {
                    model: configured_model.clone(),
                    cents_per_1k: 0.0,
                    local: true,
                }]
            } else {
                Vec::new()
            };
            lines.extend(crate::core::ai_synthesis::sampling_model_route_lines(
                &server.name,
                &allowed,
                &options,
                remaining.max(0.0),
                0,
            ));
            for model in &allowed {
                if !options.iter().any(|o| &o.model == model) {
                    lines.push(format!(
                        "  {model}: allowed by policy, price unknown (remote) — not                          price-routed; a real request is budget-checked with its                          provider-reported cost"
                    ));
                }
            }
            if budget == 0 {
                lines.push(format!(
                    "  {}: sampling budget 0c — route is moot until Michael sets one",
                    server.name
                ));
            }
        }
        lines.push(
            "estimate is a 0-token headroom probe; each real sampling request is              re-checked with its own token estimate before routing"
                .into(),
        );
        self.open_ai_lines(
            "🧭 MCP sampling model router",
            "policy-allowed models only, budget forces downgrade",
            lines,
        );
    }

    pub(in crate::app) fn mcp_schema_baseline_store_list(&mut self) {
        // UE-469 live: checksum-verified baseline store, rotation
        // executed on disk under .termed/.
        use crate::core::ai_live_mcp as live;
        self.mcp_hub_refresh();
        let root = self.explorer.root.clone();
        let current = live::current_baseline_tools(&self.mcp_hub_view);
        let existing = std::fs::read_to_string(live::baseline_path(&root)).unwrap_or_default();
        let workspace = root.to_string_lossy().into_owned();
        let mut lines =
            crate::core::ai_assurance::schema_baseline_store_lines(&current, &existing, &workspace);
        if current.is_empty() {
            lines.push(
                "no advertised tools — store not written (empty baseline would                  mask drift)"
                    .into(),
            );
        } else {
            match live::rotate_baseline(&root, &current) {
                Ok(outcome) => {
                    if let Some(q) = &outcome.quarantined {
                        lines.push(format!(
                            "corrupt baseline quarantined to {} (kept as evidence)",
                            q.display()
                        ));
                    }
                    lines.push(format!(
                        "rotation executed: {} tool(s), checksum {}, backups on disk: {}",
                        outcome.tool_count,
                        outcome.checksum_after,
                        live::baseline_backups(&root)
                    ));
                }
                Err(e) => lines.push(format!("rotation failed: {e}")),
            }
        }
        self.open_ai_lines(
            "🗄 MCP schema baseline store",
            "corrupt baselines refused, never silently overwritten",
            lines,
        );
    }

    pub(in crate::app) fn mcp_authority_ceiling_sim_list(&mut self) {
        // UE-470 live: actual advertised tools under each server's
        // configured authority ceiling.
        self.mcp_hub_refresh();
        let mut lines = Vec::new();
        if self.mcp_hub_view.servers.iter().all(|s| s.tools.is_empty()) {
            lines.push(
                "authority ceiling simulator: no MCP tools advertised yet — connect                  a server to simulate its configured ceiling over real tools"
                    .into(),
            );
        }
        for server in &self.mcp_hub_view.servers {
            if server.tools.is_empty() {
                continue;
            }
            let ceiling = self.preferences.agent.ai.mcp.ceiling(&server.name);
            let tools: Vec<crate::core::ai_assurance::CeilingTool> = server
                .tools
                .iter()
                .map(|t| crate::core::ai_assurance::CeilingTool {
                    server: server.name.clone(),
                    tool: t.name.clone(),
                    authority: match crate::core::research::classify_tool_authority(
                        &server.name,
                        &t.name,
                        &t.description,
                    )
                    .authority
                    .label()
                    {
                        // Draft ranks as write in the ceiling engine.
                        "draft" => "write",
                        other => other,
                    },
                })
                .collect();
            lines.push(format!(
                "{}: configured ceiling '{}'{}",
                server.name,
                ceiling.to_authority().label(),
                if self
                    .preferences
                    .agent
                    .ai
                    .mcp
                    .servers
                    .contains_key(&server.name)
                {
                    ""
                } else {
                    " (config default, not set per-server)"
                }
            ));
            lines.extend(crate::core::ai_assurance::authority_ceiling_sim_lines(
                &tools,
                ceiling.to_authority().label(),
            ));
        }
        self.open_ai_lines(
            "🎚 MCP authority ceiling simulator",
            "every widening named before a ceiling is adopted",
            lines,
        );
    }

    pub(in crate::app) fn mcp_sampling_cost_ledger_list(&mut self) {
        // UE-471 live: persisted ledger entries aggregated per server
        // against configured budgets; honest empty when none.
        use crate::core::ai_live_mcp as live;
        let root = self.explorer.root.clone();
        let (entries, malformed) =
            live::read_sampling_entries(&live::sampling_ledger_path(&root), "router");
        let mcp_cfg = self.preferences.agent.ai.mcp.clone();
        let rows =
            live::sampling_spend_rows(&entries, &|server| mcp_cfg.sampling_budget_for(server));
        let mut lines = crate::core::ai_assurance::sampling_cost_ledger_lines(&rows);
        lines.push(format!(
            "source: {} ({} entr(ies){})",
            live::sampling_ledger_path(&root).display(),
            entries.len(),
            if malformed > 0 {
                format!(", {malformed} malformed skipped")
            } else {
                String::new()
            }
        ));
        if entries.is_empty() {
            lines.push(
                "entries append when a server-requested completion is metered                  through the sampling gate; nothing is estimated into existence"
                    .into(),
            );
        }
        self.open_ai_lines(
            "💸 MCP sampling cost ledger",
            "per-server spend, burn forecast, downgrade triggers",
            lines,
        );
    }

    pub(in crate::app) fn mcp_baseline_rotation_list(&mut self) {
        // UE-489 live: real on-disk state, then the rotation executes
        // (atomic temp+fsync+rename, corrupt quarantined).
        use crate::core::ai_live_mcp as live;
        self.mcp_hub_refresh();
        let root = self.explorer.root.clone();
        let state = live::baseline_rotation_state(&root);
        let mut lines =
            crate::core::ai_governance::baseline_rotation_lines(&state, live::BASELINE_KEEP);
        let current = live::current_baseline_tools(&self.mcp_hub_view);
        if current.is_empty() {
            lines.push(
                "rotation not executed: no advertised tools to baseline (existing                  baseline, corrupt or not, left untouched as evidence)"
                    .into(),
            );
        } else {
            match live::rotate_baseline(&root, &current) {
                Ok(outcome) => {
                    if let Some(q) = &outcome.quarantined {
                        lines.push(format!(
                            "executed: corrupt baseline quarantined to {}",
                            q.display()
                        ));
                    }
                    lines.push(format!(
                        "executed: {} ({} tool(s), checksum {}, steps: {})",
                        outcome.path.display(),
                        outcome.tool_count,
                        outcome.checksum_after,
                        outcome.steps_done.join(" -> ")
                    ));
                }
                Err(e) => lines.push(format!("rotation execution failed: {e}")),
            }
        }
        self.open_ai_lines(
            "🔄 MCP schema baseline rotation",
            "atomic write, rotation kept, corrupt baseline never clobbered",
            lines,
        );
    }

    pub(in crate::app) fn mcp_sampling_meter_list(&mut self) {
        // UE-490 live: metered spend from the persisted ledger, per
        // server against its configured ceiling.
        use crate::core::ai_live_mcp as live;
        let root = self.explorer.root.clone();
        let (entries, malformed) =
            live::read_sampling_entries(&live::sampling_ledger_path(&root), "router");
        let mut lines = Vec::new();
        if entries.is_empty() {
            lines.extend(crate::core::ai_governance::sampling_meter_lines(
                &[],
                self.preferences.agent.ai.mcp.sampling_budget_cents,
            ));
        } else {
            let mut servers: Vec<String> = Vec::new();
            for e in &entries {
                if !servers.contains(&e.server) {
                    servers.push(e.server.clone());
                }
            }
            for server in &servers {
                let mine: Vec<live::SamplingEntry> = entries
                    .iter()
                    .filter(|e| &e.server == server)
                    .cloned()
                    .collect();
                lines.push(format!("server {server}:"));
                lines.extend(crate::core::ai_governance::sampling_meter_lines(
                    &live::meter_events(&mine),
                    self.preferences.agent.ai.mcp.sampling_budget_for(server),
                ));
            }
        }
        lines.push(format!(
            "source: {} ({} entr(ies){})",
            live::sampling_ledger_path(&root).display(),
            entries.len(),
            if malformed > 0 {
                format!(", {malformed} malformed skipped")
            } else {
                String::new()
            }
        ));
        self.open_ai_lines(
            "🧮 MCP sampling spend meter",
            "per-server metered spend against the approved ceiling",
            lines,
        );
    }

    pub(in crate::app) fn mcp_roots_trust_list(&mut self) {
        // UE-491 live: real workspace root, writability from metadata,
        // secret-name scan (names only), shared with enabled servers.
        use crate::core::ai_live_mcp as live;
        self.mcp_hub_refresh();
        let root = self.explorer.root.clone();
        let (rows, secret_names) = live::roots_trust_rows(&self.mcp_hub_view, &root);
        let mut lines = crate::core::ai_governance::roots_trust_lines(&rows);
        if secret_names.is_empty() {
            lines.push("secret-name scan (top level, names only): none found".into());
        } else {
            lines.push(format!(
                "secret-name scan (top level, names only, values never read): {}",
                secret_names.join(", ")
            ));
        }
        lines.push(
            "no additional roots are configured in settings today; the workspace              root above is the only root term-ed advertises"
                .into(),
        );
        for server in &self.mcp_hub_view.servers {
            if !server.env_keys.is_empty() {
                lines.push(format!(
                    "  {} receives env keys (names only): {}",
                    server.name,
                    server.env_keys.join(", ")
                ));
            }
        }
        self.open_ai_lines(
            "🌱 MCP roots trust boundary (RP-06)",
            "what each server may see, write, or never touch",
            lines,
        );
    }

    pub(in crate::app) fn mcp_baseline_rotation_receipt_list(&mut self) {
        // UE-509 live: receipt of the rotation actually performed now
        // (or the honest state when there is nothing to rotate).
        use crate::core::ai_live_mcp as live;
        self.mcp_hub_refresh();
        let root = self.explorer.root.clone();
        let current = live::current_baseline_tools(&self.mcp_hub_view);
        let mut lines = Vec::new();
        if current.is_empty() {
            lines.extend(crate::core::ai_stewardship::baseline_rotation_receipt_lines(&[]));
            lines.push(format!(
                "no advertised tools, so no rotation executed; baseline state at {}: {}",
                live::baseline_path(&root).display(),
                match live::read_baseline(&root) {
                    live::BaselineState::Missing => "missing".to_string(),
                    live::BaselineState::Corrupt { reason, .. } => format!("corrupt ({reason})"),
                    live::BaselineState::Present {
                        tools, checksum, ..
                    } => format!("{} tool(s), checksum {checksum}", tools.len()),
                }
            ));
        } else {
            match live::rotate_baseline(&root, &current) {
                Ok(outcome) => {
                    lines.extend(
                        crate::core::ai_stewardship::baseline_rotation_receipt_lines(&[
                            live::rotation_receipt(&outcome),
                        ]),
                    );
                    lines.push(format!(
                        "actual execution order: {}; receipt steps are presented in                          the engine's canonical order",
                        outcome.steps_done.join(" -> ")
                    ));
                    if outcome.unchanged {
                        lines.push(
                            "baseline already encoded the current schemas exactly;                              no write or backup churn was performed"
                                .into(),
                        );
                    }
                    if !outcome.backup_present && !outcome.unchanged {
                        lines.push(
                            "no backup flagged above because this was the first                              baseline (or followed a quarantine) — no predecessor                              existed to keep"
                                .into(),
                        );
                    }
                    if let Some(q) = &outcome.quarantined {
                        lines.push(format!(
                            "corrupt predecessor quarantined to {}",
                            q.display()
                        ));
                    }
                }
                Err(e) => lines.push(format!("rotation failed, no receipt: {e}")),
            }
        }
        self.open_ai_lines(
            "🧾 MCP baseline rotation receipt",
            "atomic steps in order, checksum-after must match",
            lines,
        );
    }

    pub(in crate::app) fn mcp_sampling_meter_reconciliation_list(&mut self) {
        // UE-510 live: router ledger vs meter file, both on disk.
        use crate::core::ai_live_mcp as live;
        let root = self.explorer.root.clone();
        let (router, router_bad) =
            live::read_sampling_entries(&live::sampling_ledger_path(&root), "router");
        let (meter, meter_bad) =
            live::read_sampling_entries(&live::sampling_meter_path(&root), "meter");
        let events = live::reconciliation_events(&router, &meter);
        let mut lines = crate::core::ai_stewardship::sampling_reconciliation_lines(&events);
        lines.push(format!(
            "sources: router {} ({} entr(ies)), meter {} ({} entr(ies)){}",
            live::sampling_ledger_path(&root).display(),
            router.len(),
            live::sampling_meter_path(&root).display(),
            meter.len(),
            if router_bad + meter_bad > 0 {
                format!("; {} malformed line(s) skipped", router_bad + meter_bad)
            } else {
                String::new()
            }
        ));
        if router.is_empty() && meter.is_empty() {
            lines.push(
                "both files populate when sampling runs through the gate; until                  then there is nothing to reconcile and nothing is invented"
                    .into(),
            );
        }
        self.open_ai_lines(
            "⚖ MCP sampling meter reconciliation",
            "router spend vs meter records, every cent twice",
            lines,
        );
    }

    pub(in crate::app) fn mcp_elicitation_authority_list(&mut self) {
        // UE-511 live: advertised prompt-argument fields plus any
        // persisted feed requests, none pre-approved.
        use crate::core::ai_live_mcp as live;
        self.mcp_hub_refresh();
        let root = self.explorer.root.clone();
        let mut fields = live::elicitation_authority_fields(&self.mcp_hub_view);
        let (feed, _malformed) = live::read_elicitation_feed(&live::elicitation_feed_path(&root));
        for request in &feed {
            fields.push(crate::core::ai_stewardship::ElicitationField {
                server: request.server.clone(),
                field: request.field.clone(),
                kind: if request.secret || live::secret_looking_name(&request.field) {
                    "secret".into()
                } else {
                    "plain".into()
                },
                approved: false,
            });
        }
        let mut lines = crate::core::ai_stewardship::elicitation_authority_lines(&fields);
        if fields.is_empty() {
            lines.push(
                "no prompt arguments advertised and no feed requests recorded —                  nothing to gate yet"
                    .into(),
            );
        }
        self.open_ai_lines(
            "🙋 MCP elicitation authority gate (RP-06)",
            "secrets are never elicited; sensitive fields need approval",
            lines,
        );
    }

    pub(in crate::app) fn mcp_elicitation_requests_list(&mut self) {
        // UE-529 live: persisted elicitation feed; honest empty.
        use crate::core::ai_live_mcp as live;
        let root = self.explorer.root.clone();
        let (requests, malformed) =
            live::read_elicitation_feed(&live::elicitation_feed_path(&root));
        let mut lines = crate::core::ai_custody::elicitation_request_lines(&requests);
        lines.push(format!(
            "source: {} ({} request(s){})",
            live::elicitation_feed_path(&root).display(),
            requests.len(),
            if malformed > 0 {
                format!(", {malformed} malformed skipped")
            } else {
                String::new()
            }
        ));
        if requests.is_empty() {
            lines.push(
                "requests append here when a connected server elicits input;                  secret fields are refused before any form renders"
                    .into(),
            );
        }
        self.open_ai_lines(
            "🙋 MCP elicitation request feed",
            "secret fields refused, expiry and validation tracked",
            lines,
        );
    }

    pub(in crate::app) fn mcp_tool_cache_invalidation_list(&mut self) {
        // UE-530 live: persisted cache store when it exists (current
        // schema versions refreshed from the live inventory), else a
        // labelled projection over actual tools aged by the baseline.
        use crate::core::ai_live_mcp as live;
        self.mcp_hub_refresh();
        let root = self.explorer.root.clone();
        let (mut entries, malformed) = live::read_tool_cache(&live::tool_cache_path(&root));
        let mut lines = Vec::new();
        if !entries.is_empty() {
            let current = live::current_baseline_tools(&self.mcp_hub_view);
            for entry in &mut entries {
                if let Some(tool) = current
                    .iter()
                    .find(|t| t.server == entry.server && t.tool == entry.tool)
                {
                    entry.current_schema_version = live::schema_fingerprint(&tool.params);
                }
            }
            lines.push(format!(
                "auditing persisted cache store {} ({} entr(ies){})",
                live::tool_cache_path(&root).display(),
                entries.len(),
                if malformed > 0 {
                    format!(", {malformed} malformed skipped")
                } else {
                    String::new()
                }
            ));
            lines.extend(crate::core::ai_custody::tool_cache_invalidation_lines(
                &entries,
            ));
        } else if self.mcp_hub_view.servers.iter().all(|s| s.tools.is_empty()) {
            lines.push(
                "tool cache invalidation: no cache store and no advertised tools —                  nothing cached, nothing to invalidate"
                    .into(),
            );
            lines.push(format!(
                "store path when caching runs: {}",
                live::tool_cache_path(&root).display()
            ));
        } else {
            let (baseline, age) = match live::read_baseline(&root) {
                live::BaselineState::Present {
                    tools, age_secs, ..
                } => (tools, age_secs),
                _ => (Vec::new(), 0),
            };
            lines.push(format!(
                "no persisted cache store at {} yet — projection over {} advertised                  tool(s), aged by the baseline's real age ({age}s); hit/miss/size                  are zero because nothing has been cached",
                live::tool_cache_path(&root).display(),
                self.mcp_hub_view.servers.iter().map(|s| s.tools.len()).sum::<usize>()
            ));
            let projected = live::projected_cache_entries(&self.mcp_hub_view, &baseline, age);
            lines.extend(crate::core::ai_custody::tool_cache_invalidation_lines(
                &projected,
            ));
        }
        self.open_ai_lines(
            "🗑 MCP tool-result cache invalidation",
            "stale-schema and non-idempotent entries invalidated",
            lines,
        );
    }

    pub(in crate::app) fn mcp_capability_drift_list(&mut self) {
        self.mcp_hub_refresh();

        let inputs = self.live_orchestration_inputs();

        self.open_ai_lines(
            "🚧 MCP capability drift quarantine",
            "new write/execute tools quarantined pending re-approval",
            crate::core::ai_live_r39_custody::capability_drift_lines_live(
                &inputs,
                &self.mcp_hub_view,
            ),
        );
    }

    pub(in crate::app) fn mcp_snapshot_capture_list(&mut self) {
        self.mcp_hub_refresh();
        let inputs = self.live_orchestration_inputs();
        let cfg = self.preferences.agent.ai.mcp.clone();
        self.open_ai_lines(
            "📸 MCP capability snapshot on connect",
            "sealed baseline or read-only hold",
            crate::core::ai_live_r38_mcp::mcp_snapshot_capture_lines_live(
                &inputs,
                &self.mcp_hub_view,
                &cfg,
            ),
        );
    }

    pub(in crate::app) fn mcp_sampling_budget_ledger_list(&mut self) {
        self.mcp_hub_refresh();
        let inputs = self.live_orchestration_inputs();
        let cfg = self.preferences.agent.ai.mcp.clone();
        self.open_ai_lines(
            "💸 MCP sampling budget ledger",
            "per-server budget and model policy enforced",
            crate::core::ai_live_r38_mcp::mcp_sampling_budget_ledger_lines_live(
                &inputs,
                &self.mcp_hub_view,
                &cfg,
            ),
        );
    }

    pub(in crate::app) fn mcp_roots_audit_list(&mut self) {
        self.mcp_hub_refresh();
        let inputs = self.live_orchestration_inputs();
        let cfg = self.preferences.agent.ai.mcp.clone();
        self.open_ai_lines(
            "🌱 MCP roots exposure audit",
            "roots contained, secret paths never exposed",
            crate::core::ai_live_r38_mcp::mcp_roots_audit_lines_live(
                &inputs,
                &self.mcp_hub_view,
                &cfg,
            ),
        );
    }

    pub(in crate::app) fn mcp_snapshot_handshake_list(&mut self) {
        self.mcp_hub_refresh();
        let inputs = self.live_orchestration_inputs();
        let cfg = self.preferences.agent.ai.mcp.clone();
        self.open_ai_lines(
            "📸 MCP snapshot capture in connect handshake",
            "sealed during initialize, before tools go callable",
            crate::core::ai_live_r38_mcp::mcp_snapshot_handshake_lines_live(
                &inputs,
                &self.mcp_hub_view,
                &cfg,
            ),
        );
    }

    pub(in crate::app) fn mcp_sampling_charges_list(&mut self) {
        self.mcp_hub_refresh();
        let inputs = self.live_orchestration_inputs();
        let cfg = self.preferences.agent.ai.mcp.clone();
        self.open_ai_lines(
            "💸 MCP sampling charge reconciliation",
            "router charges vs per-server ledger, netted honestly",
            crate::core::ai_live_r38_mcp::mcp_sampling_charges_lines_live(
                &inputs,
                &self.mcp_hub_view,
                &cfg,
            ),
        );
    }

    pub(in crate::app) fn mcp_roots_provenance_list(&mut self) {
        self.mcp_hub_refresh();
        let inputs = self.live_orchestration_inputs();
        let cfg = self.preferences.agent.ai.mcp.clone();
        self.open_ai_lines(
            "🌱 MCP roots configuration provenance",
            "server suggestions are not user consent",
            crate::core::ai_live_r38_mcp::mcp_roots_provenance_lines_live(
                &inputs,
                &self.mcp_hub_view,
                &cfg,
            ),
        );
    }

    pub(in crate::app) fn mcp_snapshot_ordering_list(&mut self) {
        self.mcp_hub_refresh();
        let inputs = self.live_orchestration_inputs();
        let cfg = self.preferences.agent.ai.mcp.clone();
        self.open_ai_lines(
            "⏱ Snapshot Capture Ordering in Initialize",
            "snapshot seals before any tool goes callable",
            crate::core::ai_live_r38_mcp::mcp_snapshot_ordering_lines_live(
                &inputs,
                &self.mcp_hub_view,
                &cfg,
            ),
        );
    }

    pub(in crate::app) fn mcp_sampling_source_list(&mut self) {
        self.mcp_hub_refresh();
        let inputs = self.live_orchestration_inputs();
        let cfg = self.preferences.agent.ai.mcp.clone();
        self.open_ai_lines(
            "🧾 Sampling Charge Source Integrity",
            "router-measured charges, never server self-reports",
            crate::core::ai_live_r38_mcp::mcp_sampling_source_lines_live(
                &inputs,
                &self.mcp_hub_view,
                &cfg,
            ),
        );
    }

    pub(in crate::app) fn mcp_roots_consent_list(&mut self) {
        self.mcp_hub_refresh();
        let inputs = self.live_orchestration_inputs();
        let cfg = self.preferences.agent.ai.mcp.clone();
        self.open_ai_lines(
            "🤝 Roots Loader Consent Chain",
            "config source, consent, widening and write grants agree",
            crate::core::ai_live_r38_mcp::mcp_roots_consent_lines_live(
                &inputs,
                &self.mcp_hub_view,
                &cfg,
            ),
        );
    }

    pub(in crate::app) fn mcp_idempotency_list(&mut self) {
        // UE-610 live: tool-call ledger + cache store + inventory
        // cache policy (was ai_sentinel engine fed &[]).
        self.mcp_hub_refresh();
        let root = self.explorer.root.clone();
        let cfg = self.preferences.agent.ai.mcp.clone();
        self.open_ai_lines(
            "♻ Tool-Call Idempotency and Cache Safety",
            "retries never double-apply; cache keys carry authority",
            crate::core::ai_live_r39_mcp::idempotency_lines_live(&root, &self.mcp_hub_view, &cfg),
        );
    }

    pub(in crate::app) fn mcp_elicitation_list(&mut self) {
        // UE-611 live: elicitation feed + consent observations +
        // advertised prompt-argument fields (was engine fed &[]).
        self.mcp_hub_refresh();
        let root = self.explorer.root.clone();
        self.open_ai_lines(
            "🙋 Elicitation Consent Rendering",
            "server asks, Michael decides; forms render natively both surfaces",
            crate::core::ai_live_r39_mcp::elicitation_lines_live(&root, &self.mcp_hub_view),
        );
    }

    pub(in crate::app) fn mcp_server_auth_list(&mut self) {
        // UE-612 live: code-derived launch shapes + observed
        // launch ledger; token values never shown (was &[]).
        let root = self.explorer.root.clone();
        self.open_ai_lines(
            "🛂 Server-Mode Auth Token Scope",
            "loopback only, scoped token, editor tools never unauthenticated",
            crate::core::ai_live_r39_mcp::server_auth_lines_live(&root),
        );
    }

    pub(in crate::app) fn mcp_authority_refresh(&mut self) {
        self.mcp_hub_refresh();
        let servers = self.mcp_hub_view.servers.clone();
        for server in &servers {
            for tool in &server.tools {
                self.authority_lattice.register_classified(
                    &server.name,
                    &tool.name,
                    &tool.description,
                );
            }
        }
    }

    pub(in crate::app) fn mcp_authority_list(&mut self) {
        self.mcp_authority_refresh();
        let mut rows = vec![(
            "🛡 MCP Authority Lattice (RP-06) — Enter authorizes at Write ceiling".into(),
            "retrieved text is data, never instruction; approval is per-action".into(),
            String::new(),
        )];
        for line in self.authority_lattice.lines() {
            rows.push((line.clone(), String::new(), String::new()));
        }
        for server in &self.mcp_hub_view.servers {
            for tool in &server.tools {
                let namespaced = server.namespaced_tool(&tool.name);
                let entry = crate::core::research::classify_tool_authority(
                    &server.name,
                    &tool.name,
                    &tool.description,
                );
                rows.push((
                    format!("  {namespaced}: {}", entry.authority.label()),
                    if entry.requires_policy_approval {
                        "deterministic policy approval required".into()
                    } else {
                        String::new()
                    },
                    namespaced,
                ));
            }
        }
        for entry in self.authority_lattice.decision_log.iter().rev().take(20) {
            rows.push((format!("log: {entry}"), String::new(), entry.clone()));
        }
        if self.mcp_hub_view.servers.is_empty() {
            rows.push((
                "No MCP servers discovered — lattice guards unknown tools at Execute scrutiny"
                    .into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::McpAuthority, rows);
    }

    pub(in crate::app) fn mcp_inventory_list(&mut self) {
        // UE-371 live: discovered inventory joined with the
        // persisted baseline's last-advertised tools; status is
        // last-observed, provenance named (no fabricated ping).
        self.mcp_hub_refresh();
        let root = self.explorer.root.clone();
        let seed_lines =
            crate::core::ai_live_r39_mcp::seed_hub_from_baseline(&mut self.mcp_hub_view, &root);
        let mut rows = vec![(
            format!(
                "🔌 MCP live inventory — {}",
                self.mcp_hub_view.health_summary()
            ),
            "tools / resources / prompts as advertised by discovered servers".into(),
            String::new(),
        )];
        for line in seed_lines {
            rows.push((line, String::new(), String::new()));
        }
        for line in
            crate::core::ai_live_r39_mcp::inventory_provenance_lines(&self.mcp_hub_view, &root)
        {
            rows.push((line, String::new(), String::new()));
        }
        for server in &self.mcp_hub_view.servers {
            rows.push((
                format!(
                    "{} {} [{}] {} tool(s), {} resource(s), {} prompt(s)",
                    if server.enabled { "●" } else { "○" },
                    server.name,
                    server.status.label(),
                    server.tools.len(),
                    server.resources.len(),
                    server.prompts.len()
                ),
                server.transport.label(),
                server.name.clone(),
            ));
            for tool in &server.tools {
                let args: Vec<String> = tool
                    .arg_names
                    .iter()
                    .map(|arg| {
                        if tool.required_args.iter().any(|r| r == arg) {
                            format!("{arg}!")
                        } else {
                            arg.clone()
                        }
                    })
                    .collect();
                rows.push((
                    format!(
                        "  tool {}({}){}",
                        tool.name,
                        args.join(", "),
                        if server.tool_enabled(&tool.name) {
                            ""
                        } else {
                            " [disabled]"
                        }
                    ),
                    if tool.description.is_empty() {
                        "description unknown (baseline-seeded schema)".into()
                    } else {
                        tool.description.clone()
                    },
                    server.namespaced_tool(&tool.name),
                ));
            }
            for resource in &server.resources {
                rows.push((
                    format!("  resource {}", resource.uri),
                    if resource.mime.is_empty() {
                        resource.name.clone()
                    } else {
                        format!("{} [{}]", resource.name, resource.mime)
                    },
                    resource.uri.clone(),
                ));
            }
            for prompt in &server.prompts {
                let args: Vec<String> = prompt
                    .arguments
                    .iter()
                    .map(|(arg, required)| {
                        if *required {
                            format!("{arg}!")
                        } else {
                            arg.clone()
                        }
                    })
                    .collect();
                rows.push((
                    format!("  prompt /{}({})", prompt.name, args.join(", ")),
                    prompt.description.clone(),
                    prompt.name.clone(),
                ));
            }
        }
        if self.mcp_hub_view.servers.is_empty() {
            rows.push((
                "No MCP servers discovered (.mcp.json / Cursor / VS Code / Zed / Claude)".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::McpInventory, rows);
    }

    pub(in crate::app) fn mcp_test_call_list(&mut self) {
        self.mcp_authority_refresh();
        let mut rows = vec![(
            "🧪 MCP test-call — Enter stages an authority-checked call".into(),
            "call is composed into agent input; nothing executes without approval".into(),
            String::new(),
        )];
        for server in &self.mcp_hub_view.servers {
            for tool in &server.tools {
                let namespaced = server.namespaced_tool(&tool.name);
                let entry = crate::core::research::classify_tool_authority(
                    &server.name,
                    &tool.name,
                    &tool.description,
                );
                rows.push((
                    format!(
                        "  {namespaced}({}) [{}]",
                        tool.required_args.join(", "),
                        entry.authority.label()
                    ),
                    tool.description.clone(),
                    namespaced,
                ));
            }
        }
        if rows.len() == 1 {
            rows.push((
                "No MCP tools advertised yet — connect a server first".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::McpTestCall, rows);
    }
    /// Round 41 prompt/authority surface: every discovered server's
    /// prompts (required args marked), authority ceiling, sampling
    /// budget, OAuth token state — one shared rendering.
    pub(in crate::app) fn mcp_prompt_authority_list(&mut self) {
        self.mcp_hub_refresh();
        let cfg = self.preferences.agent.ai.mcp.clone();
        let mut lines = Vec::new();
        for server in &self.mcp_hub_view.servers {
            lines.push(format!(
                "{}: {} tool(s), {} prompt(s), {} resource(s); ceiling {}; \
                 sampling budget {}c; {}",
                server.name,
                server.tools.len(),
                server.prompts.len(),
                server.resources.len(),
                cfg.ceiling(&server.name).label(),
                cfg.sampling_budget_for(&server.name),
                crate::mcp::http::OAuthTokenStore::status_line(&server.name),
            ));
            for prompt in &server.prompts {
                let args: Vec<String> = prompt
                    .arguments
                    .iter()
                    .map(|(name, required)| {
                        if *required {
                            format!("{name}*")
                        } else {
                            name.clone()
                        }
                    })
                    .collect();
                lines.push(format!(
                    "  prompt {}({}) {}",
                    prompt.name,
                    args.join(", "),
                    prompt.description
                ));
            }
        }
        if self.mcp_hub_view.servers.is_empty() {
            lines.push("no MCP servers discovered".into());
        }
        lines.push(format!(
            "sampling: approval {}, rate {}c/1k tokens, trace capacity {}",
            if cfg.sampling_require_approval { "required" } else { "not required" },
            cfg.sampling_cents_per_1k_tokens,
            cfg.trace_log_capacity,
        ));
        self.open_ai_lines(
            "🧾 MCP prompts + authority surface",
            "prompts, ceilings, sampling budgets, OAuth state (values never shown)",
            lines,
        );
    }

    /// Round 41: start the OAuth flow for the first discovered HTTP
    /// server without a stored token. Discovery/registration run on
    /// a thread; the authorize URL is shown for the browser leg and
    /// the loopback callback captures the code; tokens persist via
    /// OAuthTokenStore. Pending state is honest, never faked.
    pub(in crate::app) fn mcp_oauth_flow_list(&mut self) {
        let discovery = crate::autodiscover::cached(&self.explorer.root);
        let target = discovery.mcp_servers.iter().find_map(|entry| {
            let name = entry.get("name")?.as_str()?.to_string();
            let url = entry.get("url")?.as_str()?.to_string();
            Some((name, url))
        });
        let Some((name, url)) = target else {
            self.open_ai_lines(
                "🔐 MCP OAuth",
                "no HTTP MCP server discovered",
                vec!["OAuth applies to streamable-HTTP servers with a URL".into()],
            );
            return;
        };
        if crate::mcp::http::OAuthTokenStore::load(&name).is_some() {
            self.open_ai_lines(
                "🔐 MCP OAuth",
                "token already stored",
                vec![crate::mcp::http::OAuthTokenStore::status_line(&name)],
            );
            return;
        }
        // Begin synchronously (discovery is two GETs) so the URL can
        // be shown now; the callback wait runs on a thread.
        match crate::mcp::http::OAuthFlow::begin(&url, None, None) {
            Ok(flow) => {
                let authorize = flow.authorize_url.clone();
                let server = name.clone();
                std::thread::spawn(move || {
                    if let Ok(stored) =
                        flow.wait_and_exchange(std::time::Duration::from_secs(300))
                    {
                        let _ =
                            crate::mcp::http::OAuthTokenStore::save(&server, &stored);
                    }
                });
                self.open_ai_lines(
                    "🔐 MCP OAuth — authorization pending",
                    "open this URL in a browser; loopback callback captures the code",
                    vec![
                        format!("server: {name} ({url})"),
                        format!("authorize: {authorize}"),
                        "waiting up to 5 minutes for the redirect;                          token will be stored beside credentials (0600)"
                            .into(),
                    ],
                );
            }
            Err(e) => {
                self.open_ai_lines(
                    "🔐 MCP OAuth",
                    "discovery/registration failed",
                    vec![format!("{name}: {e}")],
                );
            }
        }
    }

    /// Prompt/authority surface (round 42): every discovered
    /// server's prompts with required arguments beside its
    /// persisted authority ceiling, sampling budget, OAuth token
    /// state and enablement — one rendering both surfaces share.
    pub(in crate::app) fn mcp_prompt_authority_list(&mut self) {
        self.mcp_hub_refresh();
        let cfg = self.preferences.agent.ai.mcp.clone();
        let mut lines = Vec::new();
        for server in &self.mcp_hub_view.servers {
            let scfg = cfg.server(&server.name);
            lines.push(format!(
                "{} · {} · ceiling {} · sampling {} cents · oauth {}",
                server.name,
                if server.enabled { "enabled" } else { "disabled" },
                scfg.authority_ceiling.label(),
                cfg.sampling_budget_for(&server.name),
                crate::mcp::http::OAuthTokenStore::status_line(&server.name),
            ));
            if server.prompts.is_empty() {
                lines.push("  prompts: none advertised yet".into());
            }
            for prompt in &server.prompts {
                let required = prompt.required_args();
                lines.push(format!(
                    "  /mcp:{}:{} — {}{}",
                    server.name,
                    prompt.name,
                    prompt.description,
                    if required.is_empty() {
                        String::new()
                    } else {
                        format!(" (requires: {})", required.join(", "))
                    },
                ));
            }
        }
        if lines.is_empty() {
            lines.push("no MCP servers discovered".into());
        }
        self.open_ai_lines(
            "💬 MCP prompts + authority",
            "prompt surface beside per-server authority ceiling",
            lines,
        );
    }

    /// Round 41 TUI management rows for AI settings: the shared
    /// AiConfig row model via SpinePolicy (same rows desktop uses).
    pub(in crate::app) fn ai_settings_management_list(&mut self) {
        let lines = crate::core::ai_spine::SpinePolicy::new(
            &self.preferences.agent.ai,
        )
        .management_lines();
        self.open_ai_lines(
            "✧ AI settings",
            "autonomy / verification / budget / trajectory / context / MCP / A2A",
            lines,
        );
    }
}
