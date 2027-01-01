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
        self.mcp_hub_view = hub;
    }

    pub(in crate::app) fn mcp_hub_list(&mut self) {
        self.mcp_hub_refresh();
        let mut rows = vec![(
            format!("🔌 {}", self.mcp_hub_view.health_summary()),
            "Enter toggles server/tool; tools join agent surface permission-gated".into(),
            String::new(),
        )];
        for line in self.mcp_hub_view.summary_lines() {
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
                server.transport.label(),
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
        let commands = self.mcp_hub_view.prompt_commands();
        let mut rows = vec![(
            format!("💬 {} MCP prompt command(s)", commands.len()),
            "Enter stages /mcp:server:prompt in agent input".into(),
            String::new(),
        )];
        for command in &commands {
            rows.push((
                format!("/{} — {}", command.slug, command.title),
                if command.required_args.is_empty() {
                    format!("{} · {}", command.server, command.prompt)
                } else {
                    format!("requires: {}", command.required_args.join(", "))
                },
                command.slug.clone(),
            ));
        }
        if commands.is_empty() {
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
        let mut rows = vec![(
            format!("🎲 sampling policy: {}", self.mcp_sampling.summary_line()),
            "servers request completions only through this gate".into(),
            String::new(),
        )];
        for server in &self.mcp_hub_view.servers {
            rows.push((
                format!(
                    "{}: remaining {} of {}",
                    server.name,
                    crate::core::mcp_hub::format_cents(self.mcp_sampling.remaining(&server.name)),
                    crate::core::mcp_hub::format_cents(self.mcp_sampling.per_server_budget_cents),
                ),
                String::new(),
                String::new(),
            ));
        }
        if self.mcp_hub_view.servers.is_empty() {
            rows.push((
                "No MCP servers discovered yet".into(),
                String::new(),
                String::new(),
            ));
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
            provider_installed: false,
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
        use crate::core::ai_frontier::{ToolEffect, cache_decision};
        let lines = vec![
            format!(
                "read-only deterministic: {}",
                cache_decision(ToolEffect::ReadOnly, true, 300)
            ),
            format!("write: {}", cache_decision(ToolEffect::Write, false, 0)),
            format!("execute: {}", cache_decision(ToolEffect::Execute, false, 0)),
            format!(
                "delegate: {}",
                cache_decision(ToolEffect::Delegate, false, 0)
            ),
            format!("payment: {}", cache_decision(ToolEffect::Payment, false, 0)),
        ];
        self.open_ai_lines(
            "♻ MCP cache and idempotency planner",
            "writes never replay; reads cache only when deterministic",
            lines,
        );
    }

    pub(in crate::app) fn mcp_capability_matrix_list(&mut self) {
        self.open_ai_lines(
            "🧩 MCP capability negotiation",
            "downgrades named, never silent feature loss",
            crate::core::ai_frontier::CapabilityMatrix::standard().lines(),
        );
    }

    pub(in crate::app) fn mcp_resource_subscriptions_list(&mut self) {
        let subs: Vec<crate::core::ai_frontier::ResourceSub> = self
            .mcp_hub_view
            .servers
            .iter()
            .flat_map(|s| {
                s.resources
                    .iter()
                    .map(|r| crate::core::ai_frontier::ResourceSub {
                        uri: r.uri.clone(),
                        in_context: true,
                        last_change_secs_ago: 0,
                        bytes: 4096,
                    })
            })
            .collect();
        let mut lines = crate::core::ai_frontier::subscription_plan(&subs, 262_144);
        if subs.is_empty() {
            lines.insert(0, "no MCP resources advertised yet".into());
        }
        self.open_ai_lines(
            "📡 MCP resource subscriptions",
            "subscribe only to what is in active context",
            lines,
        );
    }

    pub(in crate::app) fn mcp_schema_drift_list(&mut self) {
        let mut current: std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<String, String>,
        > = Default::default();
        for s in &self.mcp_hub_view.servers {
            for t in &s.tools {
                current.insert(format!("{}__{}", s.name, t.name), Default::default());
            }
        }
        self.open_ai_lines(
            "🧩 MCP schema drift detector",
            "breaking changes require fresh authority approval",
            crate::core::ai_orchestration::schema_drift(&current, &current),
        );
    }

    pub(in crate::app) fn mcp_elicitation_form_list(&mut self) {
        let fields = vec![
            crate::core::ai_orchestration::ElicitField {
                name: "purpose".into(),
                kind: "string",
                required: true,
                value: String::new(),
            },
            crate::core::ai_orchestration::ElicitField {
                name: "api_key".into(),
                kind: "secret",
                required: false,
                value: String::new(),
            },
        ];
        self.open_ai_lines(
            "📝 MCP elicitation form",
            "typed fields, validation, secrets masked everywhere",
            crate::core::ai_orchestration::elicitation_lines(&fields),
        );
    }

    pub(in crate::app) fn mcp_sampling_budget_list(&mut self) {
        let mut lines: Vec<String> = self
            .mcp_hub_view
            .servers
            .iter()
            .map(|s| {
                crate::core::ai_orchestration::sampling_verdict(
                    &crate::core::ai_orchestration::SamplingBudget {
                        server: s.name.clone(),
                        tokens_used: 0,
                        token_cap: 100_000,
                        cents_used: 0.0,
                        cent_cap: 100.0,
                    },
                    4_000,
                    2.0,
                )
            })
            .collect();
        if lines.is_empty() {
            lines.push("no MCP servers — sampling budget governor idle".into());
        }
        self.open_ai_lines(
            "💰 MCP sampling budget governor",
            "per-server token/cost ceilings, typed denials",
            lines,
        );
    }

    pub(in crate::app) fn mcp_schema_snapshot_list(&mut self) {
        self.mcp_hub_refresh();
        let current: Vec<crate::core::ai_synthesis::ToolSchema> = self
            .mcp_hub_view
            .servers
            .iter()
            .flat_map(|srv| {
                srv.tools
                    .iter()
                    .map(move |t| crate::core::ai_synthesis::ToolSchema {
                        server: srv.name.clone(),
                        tool: t.name.clone(),
                        params: t.arg_names.clone(),
                    })
            })
            .collect();
        let mut lines = crate::core::ai_synthesis::schema_snapshot_lines(&[], &current);
        lines.push(format!(
            "snapshot text ({} tool(s)) ready to persist as baseline",
            current.len()
        ));
        self.open_ai_lines(
            "📸 MCP schema snapshot",
            "stored baseline arms breaking-drift detection across sessions",
            lines,
        );
    }

    pub(in crate::app) fn mcp_decision_replay_list(&mut self) {
        let log: Vec<crate::core::ai_synthesis::LoggedDecision> = self
            .authority_lattice
            .decision_log
            .iter()
            .filter_map(|entry| {
                let tool = entry.split_whitespace().next()?.to_string();
                let authority = if entry.contains("authority=Read") {
                    "read"
                } else if entry.contains("authority=Write") {
                    "write"
                } else if entry.contains("authority=Execute") {
                    "execute"
                } else if entry.contains("authority=Delegate") {
                    "delegate"
                } else if entry.contains("authority=Payment") {
                    "payment"
                } else {
                    "execute"
                };
                Some(crate::core::ai_synthesis::LoggedDecision {
                    tool,
                    authority,
                    allowed: entry.ends_with("allow"),
                })
            })
            .collect();
        self.open_ai_lines(
            "⏪ MCP decision-log replay",
            "proposed ceiling tested against what actually happened",
            crate::core::ai_synthesis::decision_log_replay_lines(&log, "write"),
        );
    }

    pub(in crate::app) fn mcp_sampling_model_route_list(&mut self) {
        self.mcp_hub_refresh();
        let server = self
            .mcp_hub_view
            .servers
            .first()
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "no server discovered".into());
        self.open_ai_lines(
            "🧭 MCP sampling model router",
            "policy-allowed models only, budget forces downgrade",
            crate::core::ai_synthesis::sampling_model_route_lines(
                &server,
                &["local-onnx".into()],
                &[crate::core::ai_synthesis::SamplingModelOption {
                    model: "local-onnx".into(),
                    cents_per_1k: 0.0,
                    local: true,
                }],
                100.0,
                2000,
            ),
        );
    }

    pub(in crate::app) fn mcp_schema_baseline_store_list(&mut self) {
        self.mcp_hub_refresh();
        let current: Vec<crate::core::ai_assurance::BaselineTool> = self
            .mcp_hub_view
            .servers
            .iter()
            .flat_map(|srv| {
                srv.tools
                    .iter()
                    .map(move |t| crate::core::ai_assurance::BaselineTool {
                        server: srv.name.clone(),
                        tool: t.name.clone(),
                        params: t.arg_names.clone(),
                    })
            })
            .collect();
        let workspace = self.explorer.root.to_string_lossy().into_owned();
        self.open_ai_lines(
            "🗄 MCP schema baseline store",
            "corrupt baselines refused, never silently overwritten",
            crate::core::ai_assurance::schema_baseline_store_lines(&current, "", &workspace),
        );
    }

    pub(in crate::app) fn mcp_authority_ceiling_sim_list(&mut self) {
        self.mcp_hub_refresh();
        let tools: Vec<crate::core::ai_assurance::CeilingTool> = self
            .mcp_hub_view
            .servers
            .iter()
            .flat_map(|srv| {
                srv.tools
                    .iter()
                    .map(move |t| crate::core::ai_assurance::CeilingTool {
                        server: srv.name.clone(),
                        tool: t.name.clone(),
                        authority: crate::core::research::classify_tool_authority(
                            &srv.name,
                            &t.name,
                            &t.description,
                        )
                        .authority
                        .label(),
                    })
            })
            .collect();
        self.open_ai_lines(
            "🎚 MCP authority ceiling simulator",
            "every widening named before a ceiling is adopted",
            crate::core::ai_assurance::authority_ceiling_sim_lines(&tools, "write"),
        );
    }

    pub(in crate::app) fn mcp_sampling_cost_ledger_list(&mut self) {
        self.open_ai_lines(
            "💸 MCP sampling cost ledger",
            "per-server spend, burn forecast, downgrade triggers",
            crate::core::ai_assurance::sampling_cost_ledger_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_baseline_rotation_list(&mut self) {
        let workspace = self.explorer.root.to_string_lossy().into_owned();
        let state = crate::core::ai_governance::BaselineRotation {
            path: format!("{workspace}/.termed/mcp-schema-baseline.txt"),
            exists: false,
            size_bytes: 0,
            checksum_ok: false,
            backups: 0,
        };
        self.open_ai_lines(
            "🔄 MCP schema baseline rotation",
            "atomic write, rotation kept, corrupt baseline never clobbered",
            crate::core::ai_governance::baseline_rotation_lines(&state, 5),
        );
    }

    pub(in crate::app) fn mcp_sampling_meter_list(&mut self) {
        self.open_ai_lines(
            "🧮 MCP sampling spend meter",
            "per-server metered spend against the approved ceiling",
            crate::core::ai_governance::sampling_meter_lines(&[], 0),
        );
    }

    pub(in crate::app) fn mcp_roots_trust_list(&mut self) {
        self.mcp_hub_refresh();
        let workspace = self.explorer.root.to_string_lossy().into_owned();
        let roots: Vec<crate::core::ai_governance::RootTrust> = self
            .mcp_hub_view
            .servers
            .iter()
            .map(|srv| crate::core::ai_governance::RootTrust {
                root: workspace.clone(),
                writable: false,
                contains_secrets: false,
                shared_with: srv.name.clone(),
            })
            .collect();
        self.open_ai_lines(
            "🌱 MCP roots trust boundary (RP-06)",
            "what each server may see, write, or never touch",
            crate::core::ai_governance::roots_trust_lines(&roots),
        );
    }

    pub(in crate::app) fn mcp_baseline_rotation_receipt_list(&mut self) {
        let workspace = self.explorer.root.to_string_lossy().into_owned();
        let receipts = vec![crate::core::ai_stewardship::BaselineRotationReceipt {
            path: format!("{workspace}/.termed/mcp-schema-baseline.txt"),
            steps_done: vec![],
            checksum_before: String::new(),
            checksum_after: String::new(),
            expected_checksum: String::new(),
            backup_present: false,
        }];
        self.open_ai_lines(
            "🧾 MCP baseline rotation receipt",
            "atomic steps in order, checksum-after must match",
            crate::core::ai_stewardship::baseline_rotation_receipt_lines(&receipts),
        );
    }

    pub(in crate::app) fn mcp_sampling_meter_reconciliation_list(&mut self) {
        self.open_ai_lines(
            "⚖ MCP sampling meter reconciliation",
            "router spend vs meter records, every cent twice",
            crate::core::ai_stewardship::sampling_reconciliation_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_elicitation_authority_list(&mut self) {
        self.open_ai_lines(
            "🙋 MCP elicitation authority gate (RP-06)",
            "secrets are never elicited; sensitive fields need approval",
            crate::core::ai_stewardship::elicitation_authority_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_elicitation_requests_list(&mut self) {
        self.open_ai_lines(
            "🙋 MCP elicitation request feed",
            "secret fields refused, expiry and validation tracked",
            crate::core::ai_custody::elicitation_request_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_tool_cache_invalidation_list(&mut self) {
        self.open_ai_lines(
            "🗑 MCP tool-result cache invalidation",
            "stale-schema and non-idempotent entries invalidated",
            crate::core::ai_custody::tool_cache_invalidation_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_capability_drift_list(&mut self) {
        self.open_ai_lines(
            "🚧 MCP capability drift quarantine",
            "new write/execute tools quarantined pending re-approval",
            crate::core::ai_custody::capability_drift_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_snapshot_capture_list(&mut self) {
        self.open_ai_lines(
            "📸 MCP capability snapshot on connect",
            "sealed baseline or read-only hold",
            crate::core::ai_verdict::mcp_snapshot_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_sampling_budget_ledger_list(&mut self) {
        self.open_ai_lines(
            "💸 MCP sampling budget ledger",
            "per-server budget and model policy enforced",
            crate::core::ai_verdict::sampling_budget_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_roots_audit_list(&mut self) {
        self.open_ai_lines(
            "🌱 MCP roots exposure audit",
            "roots contained, secret paths never exposed",
            crate::core::ai_verdict::roots_audit_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_snapshot_handshake_list(&mut self) {
        self.open_ai_lines(
            "📸 MCP snapshot capture in connect handshake",
            "sealed during initialize, before tools go callable",
            crate::core::ai_closure::snapshot_handshake_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_sampling_charges_list(&mut self) {
        self.open_ai_lines(
            "💸 MCP sampling charge reconciliation",
            "router charges vs per-server ledger, netted honestly",
            crate::core::ai_closure::sampling_charges_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_roots_provenance_list(&mut self) {
        self.open_ai_lines(
            "🌱 MCP roots configuration provenance",
            "server suggestions are not user consent",
            crate::core::ai_closure::roots_provenance_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_snapshot_ordering_list(&mut self) {
        self.open_ai_lines(
            "⏱ Snapshot Capture Ordering in Initialize",
            "snapshot seals before any tool goes callable",
            crate::core::ai_continuity::snapshot_ordering_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_sampling_source_list(&mut self) {
        self.open_ai_lines(
            "🧾 Sampling Charge Source Integrity",
            "router-measured charges, never server self-reports",
            crate::core::ai_continuity::sampling_source_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_roots_consent_list(&mut self) {
        self.open_ai_lines(
            "🤝 Roots Loader Consent Chain",
            "config source, consent, widening and write grants agree",
            crate::core::ai_continuity::roots_consent_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_idempotency_list(&mut self) {
        self.open_ai_lines(
            "♻ Tool-Call Idempotency and Cache Safety",
            "retries never double-apply; cache keys carry authority",
            crate::core::ai_sentinel::mcp_idempotency_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_elicitation_list(&mut self) {
        self.open_ai_lines(
            "🙋 Elicitation Consent Rendering",
            "server asks, Michael decides; forms render natively both surfaces",
            crate::core::ai_sentinel::mcp_elicitation_lines(&[]),
        );
    }

    pub(in crate::app) fn mcp_server_auth_list(&mut self) {
        self.open_ai_lines(
            "🛂 Server-Mode Auth Token Scope",
            "loopback only, scoped token, editor tools never unauthenticated",
            crate::core::ai_sentinel::mcp_server_auth_lines(&[]),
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
        self.mcp_hub_refresh();
        let mut rows = vec![(
            format!(
                "🔌 MCP live inventory — {}",
                self.mcp_hub_view.health_summary()
            ),
            "tools / resources / prompts as advertised by discovered servers".into(),
            String::new(),
        )];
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
                rows.push((
                    format!("  tool {}({})", tool.name, tool.arg_names.join(", ")),
                    tool.description.clone(),
                    server.namespaced_tool(&tool.name),
                ));
            }
            for resource in &server.resources {
                rows.push((
                    format!("  resource {}", resource.uri),
                    resource.name.clone(),
                    resource.uri.clone(),
                ));
            }
            for prompt in &server.prompts {
                rows.push((
                    format!("  prompt /{}", prompt.name),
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
}
