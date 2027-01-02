//! Round 39 packet P6: live-input adapters for UE-357/359/371
//! (MCP hub panel, sampling policy gate, live inventory panel) and
//! UE-610/611/612 (tool-call idempotency + authority-keyed cache,
//! elicitation consent rendering, server-mode auth token scope).
//! UE-549/550/551 already went live in round 38
//! (`ai_live_r38_mcp.rs`); their call sites in `src/app/mcp.rs`
//! already pass the discovered hub + persisted `McpConfig`, so this
//! packet makes no redundant change there.
//!
//! What was fake before this packet:
//! - UE-357/371 rendered the discovered hub, but the hub refresh
//!   ignored persisted per-server policy (`McpConfig` enable/tool
//!   disables, authority ceilings, sampling budgets) and had no
//!   inventory at all until a server connected in-session — the
//!   persisted schema baseline (real advertised tools from an
//!   earlier connect) was never joined back in, and status
//!   provenance ("unknown" = never contacted) was not named.
//! - UE-359 read `App::mcp_sampling`, a `SamplingPolicy::default()`
//!   that nothing ever seeds from config, over a hub view it never
//!   refreshed: always $0.00/server, no servers, no spend. It now
//!   derives the policy from persisted `McpConfig` and spend from
//!   the persisted sampling ledger (plus any in-memory spend).
//! - UE-610/611/612 fed their `ai_sentinel` engines `&[]`.
//!
//! Sources now: the discovered hub inventory (servers/tools/
//! resources/prompts/status, env-key *names* only), persisted
//! `McpConfig` policy, the persisted schema baseline, and stores
//! under `<workspace>/.termed/`: sampling ledger, elicitation feed,
//! tool-result cache, plus two ledgers this packet introduces —
//! `mcp-tool-calls.jsonl` (per-tool idempotency observations) and
//! `mcp-server-auth.jsonl` (observed server-mode launches) — read
//! here, written by the execution paths that observe those events,
//! never by panel opens. Opening a panel manufactures no consent,
//! approval, connect capture, or token.
//!
//! Honesty rules (round-37/38 pattern): absent stores are honest
//! empty states naming the path and what populates it; malformed
//! lines are counted; unknown quantities (live ping, retry counts
//! for cache-only records, whether a cache key embeds authority
//! when its format carries no authority segment, a separate
//! `--mcp-server` process's launch flags) are named unknown rather
//! than invented into engine booleans. Secret values are never
//! read or rendered: env-key names, field names, token scope and
//! presence only.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::ai_frontier::ToolEffect;
use super::ai_live_harness as harness;
use super::ai_live_mcp as live;
use super::ai_sentinel::{
    McpElicitation, McpIdempotency, McpServerAuth, mcp_elicitation_lines, mcp_idempotency_lines,
    mcp_server_auth_lines,
};
use super::mcp_hub::{Hub, McpToolView, ServerStatus, format_cents};
use super::research::classify_tool_authority;
use crate::config::McpConfig;

// ---------- persisted stores (.termed/) ----------

/// Per-tool idempotency observations written by the MCP call path:
/// `{server, tool, idempotency_key_sent, retries,
/// duplicate_effects, cache_key_includes_authority, write_cached,
/// cancellation_propagated, ts_unix}`.
pub fn tool_calls_ledger_path(root: &Path) -> PathBuf {
    harness::store_path(root, "mcp-tool-calls.jsonl")
}

/// Observed server-mode launches written by whoever starts one:
/// `{endpoint, loopback_only, token_required, token_scoped,
/// write_tools_exposed, write_requires_approval, token_logged,
/// ts_unix}`. Token *values* are never recorded here.
pub fn server_auth_ledger_path(root: &Path) -> PathBuf {
    harness::store_path(root, "mcp-server-auth.jsonl")
}

fn str_field(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}
fn u64_field(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}
fn bool_field(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn discovery_line(hub: &Hub) -> String {
    format!(
        "discovery: {} MCP server(s) from real config files (.mcp.json / Cursor / VS Code / Zed / Claude); inventory is what each has actually advertised",
        hub.servers.len()
    )
}

// ---------- UE-357 / UE-371: hub + inventory provenance ----------

/// Join the persisted schema baseline back into the hub view: a
/// discovered server with no in-session inventory gets the tools it
/// advertised when the baseline was sealed (argument names, `!` =
/// required). This is last-known advertised inventory, not a live
/// connection — the returned lines say so, and status is left
/// untouched (still `unknown` until a client actually connects).
/// Servers absent from discovery are not resurrected.
pub fn seed_hub_from_baseline(hub: &mut Hub, root: &Path) -> Vec<String> {
    let mut lines = Vec::new();
    match live::read_baseline(root) {
        live::BaselineState::Missing => lines.push(format!(
            "inventory source: no persisted schema baseline at {} yet — tools/resources/prompts join when a server connects and advertises them",
            live::baseline_path(root).display()
        )),
        live::BaselineState::Corrupt { reason, size_bytes } => lines.push(format!(
            "! persisted schema baseline at {} is corrupt ({reason}, {size_bytes} B) — not joined into the hub; left in place as evidence",
            live::baseline_path(root).display()
        )),
        live::BaselineState::Present {
            tools,
            age_secs,
            checksum,
            ..
        } => {
            let mut seeded = 0usize;
            for server in &mut hub.servers {
                if !server.tools.is_empty() {
                    continue;
                }
                for tool in tools.iter().filter(|t| t.server == server.name) {
                    let arg_names: Vec<String> = tool
                        .params
                        .iter()
                        .map(|p| p.strip_suffix('!').unwrap_or(p).to_string())
                        .collect();
                    let required: Vec<String> = tool
                        .params
                        .iter()
                        .filter_map(|p| p.strip_suffix('!').map(str::to_string))
                        .collect();
                    server
                        .tools
                        .push(McpToolView::new(tool.tool.clone(), "").with_args(arg_names, required));
                    seeded += 1;
                }
            }
            if seeded > 0 {
                lines.push(format!(
                    "inventory source: {seeded} tool(s) seeded from the persisted schema baseline at {} (age {age_secs}s, checksum {checksum}) — last advertised schemas, descriptions unknown, NOT a live connection; status stays as last observed",
                    live::baseline_path(root).display()
                ));
            } else {
                lines.push(format!(
                    "inventory source: persisted schema baseline at {} ({} tool(s), age {age_secs}s, checksum {checksum}); in-session advertised inventory already present where shown",
                    live::baseline_path(root).display(),
                    tools.len()
                ));
            }
        }
    }
    lines
}

/// UE-357 provenance/policy lines for the hub panel: per-server
/// persisted policy (ceiling, sampling budget, config-disabled
/// tools), env-key names, and what each status actually means.
/// Call after `seed_hub_from_baseline` so counts match the rows.
pub fn hub_policy_lines(hub: &Hub, cfg: &McpConfig) -> Vec<String> {
    let mut lines = vec![discovery_line(hub)];
    for server in &hub.servers {
        let server_cfg = cfg.server(&server.name);
        let persisted = if cfg.servers.contains_key(&server.name) {
            "persisted in settings"
        } else {
            "config defaults (not set per-server)"
        };
        lines.push(format!(
            "  {}: ceiling {} · sampling budget {}/server · {} · env keys present (names only, values never read): {}",
            server.name,
            cfg.ceiling(&server.name).label(),
            format_cents(cfg.sampling_budget_for(&server.name)),
            persisted,
            if server.env_keys.is_empty() {
                "none".to_string()
            } else {
                server.env_keys.join(", ")
            }
        ));
        if !server_cfg.disabled_tools.is_empty() {
            lines.push(format!(
                "    tools disabled in persisted config: {}",
                server_cfg.disabled_tools.join(", ")
            ));
        }
        if matches!(server.status, ServerStatus::Unknown) {
            lines.push(format!(
                "    {} has not been contacted this session — status unknown is honest, no ping is fabricated on panel open",
                server.name
            ));
        }
    }
    if hub.servers.is_empty() {
        lines.push(
            "  no servers discovered — add one to .mcp.json (or a Cursor/VS Code/Zed/Claude config) and reopen; nothing is invented in the meantime"
                .into(),
        );
    }
    lines
}

/// UE-371 provenance lines for the live inventory panel.
pub fn inventory_provenance_lines(hub: &Hub, root: &Path) -> Vec<String> {
    let connected = hub
        .servers
        .iter()
        .filter(|s| s.status.is_connected())
        .count();
    let mut lines = vec![
        discovery_line(hub),
        format!(
            "status is last-observed client state ({connected} connected of {}); there is no live ping on panel open, so a silent server still shows its last observed status",
            hub.servers.len()
        ),
    ];
    lines.extend(seed_note_only(root));
    lines
}

fn seed_note_only(root: &Path) -> Vec<String> {
    // Provenance without mutating: the app seeds before rendering
    // rows, this names the baseline the seeded rows came from.
    match live::read_baseline(root) {
        live::BaselineState::Present {
            tools,
            age_secs,
            checksum,
            ..
        } => vec![format!(
            "baseline: {} tool(s) at {} (age {age_secs}s, checksum {checksum}); rows with no description are baseline-seeded last-advertised schemas",
            tools.len(),
            live::baseline_path(root).display()
        )],
        live::BaselineState::Missing => vec![format!(
            "baseline: none at {} yet — inventory is in-session advertised state only",
            live::baseline_path(root).display()
        )],
        live::BaselineState::Corrupt { reason, size_bytes } => vec![format!(
            "! baseline at {} is corrupt ({reason}, {size_bytes} B) — inventory rows are in-session state only",
            live::baseline_path(root).display()
        )],
    }
}

// ---------- UE-359: sampling policy gate ----------

/// Per-server spend from the persisted sampling ledger, merged with
/// in-memory spend by taking the larger figure per server (the two
/// record the same metered completions through different paths;
/// summing would double-count, and the panel names both sources).
pub fn sampling_spent_by_server(
    root: &Path,
    in_memory_spent: &[(String, u64)],
) -> (BTreeMap<String, u64>, Vec<String>) {
    let path = live::sampling_ledger_path(root);
    let (entries, malformed) = live::read_sampling_entries(&path, "router");
    let mut ledger: BTreeMap<String, u64> = BTreeMap::new();
    for entry in &entries {
        *ledger.entry(entry.server.clone()).or_insert(0) += entry.cents;
    }
    let mut spent = ledger.clone();
    for (server, cents) in in_memory_spent {
        let slot = spent.entry(server.clone()).or_insert(0);
        *slot = (*slot).max(*cents);
    }
    let mut lines = vec![format!(
        "spend source: {} ledger entr(ies) at {}{}; in-memory spend for {} server(s); per-server spend shown is the larger of the two records, never their sum",
        entries.len(),
        path.display(),
        if malformed > 0 {
            format!(" ({malformed} malformed line(s) skipped)")
        } else {
            String::new()
        },
        in_memory_spent.len()
    )];
    if entries.is_empty() && in_memory_spent.is_empty() {
        lines.push(
            "no sampling spend recorded yet — entries append when a server-requested completion is metered through this gate; remaining budget below is the full configured budget, not an estimate"
                .into(),
        );
    }
    (spent, lines)
}

/// UE-359 lines: the gate as configured (persisted `McpConfig`:
/// per-server budget overrides over the global budget, approval
/// requirement, model allowlist) against recorded spend, for every
/// discovered server plus any server with recorded spend. A budget
/// of 0 is sampling off, named as such.
pub fn sampling_gate_lines(
    root: &Path,
    hub: &Hub,
    cfg: &McpConfig,
    in_memory_spent: &[(String, u64)],
) -> Vec<String> {
    let (spent, source_lines) = sampling_spent_by_server(root, in_memory_spent);
    let mut policy = cfg.sampling_policy();
    policy.spent = spent.iter().map(|(s, c)| (s.clone(), *c)).collect();
    let mut lines = vec![
        harness::panel_header(
            "MCP sampling policy gate (UE-359)",
            &[("servers", hub.servers.len())],
        ),
        format!("policy: {}", policy.summary_line()),
        format!(
            "gate order: {}approval (when required) -> model allowlist -> per-server budget; server-initiated sampling requests route through this gate before any provider is touched, and opening this panel approves nothing",
            if cfg.sampling_require_approval {
                ""
            } else {
                "no "
            }
        ),
    ];
    lines.extend(source_lines);
    let mut servers: Vec<String> = hub.servers.iter().map(|s| s.name.clone()).collect();
    for server in spent.keys() {
        if !servers.contains(server) {
            servers.push(server.clone());
        }
    }
    if servers.is_empty() {
        lines.push(
            "no MCP servers discovered and no recorded spend — the gate is configured but nothing can request sampling yet"
                .into(),
        );
    }
    for server in &servers {
        let budget = cfg.sampling_budget_for(server);
        let used = spent.get(server).copied().unwrap_or(0);
        if budget == 0 {
            lines.push(format!(
                "  {server}: sampling OFF (budget $0.00 in config{}); recorded spend {}",
                if cfg
                    .servers
                    .get(server)
                    .is_some_and(|c| c.sampling_budget_cents == Some(0))
                {
                    ", per-server override"
                } else {
                    ", global budget"
                },
                format_cents(used)
            ));
        } else {
            lines.push(format!(
                "  {server}: remaining {} of {} (spent {}){}",
                format_cents(budget.saturating_sub(used)),
                format_cents(budget),
                format_cents(used),
                if used > budget {
                    " — OVER BUDGET: further sampling is refused until the budget is raised"
                } else {
                    ""
                }
            ));
        }
    }
    lines
}

// ---------- UE-610: idempotency + authority-keyed cache ----------

/// Engine records from the tool-call ledger only (complete fields,
/// observed by the call path). Deduped by namespaced tool, latest
/// record wins. Returns (records, malformed, present).
pub fn idempotency_records(root: &Path) -> (Vec<McpIdempotency>, usize, bool) {
    let read = harness::read_jsonl(&tool_calls_ledger_path(root));
    let mut by_tool: BTreeMap<String, McpIdempotency> = BTreeMap::new();
    for value in &read.values {
        let server = str_field(value, "server");
        let tool = str_field(value, "tool");
        let namespaced = if server.is_empty() || tool.contains("__") {
            tool
        } else {
            format!("{server}__{tool}")
        };
        if namespaced.is_empty() {
            continue;
        }
        by_tool.insert(
            namespaced.clone(),
            McpIdempotency {
                tool: namespaced,
                idempotency_key_sent: bool_field(value, "idempotency_key_sent"),
                retries: u64_field(value, "retries"),
                duplicate_effects: u64_field(value, "duplicate_effects"),
                cache_key_includes_authority: bool_field(value, "cache_key_includes_authority"),
                write_cached: bool_field(value, "write_cached"),
                cancellation_propagated: bool_field(value, "cancellation_propagated"),
            },
        );
    }
    (
        by_tool.into_values().collect(),
        read.malformed,
        read.present,
    )
}

/// Does a persisted cache key demonstrably carry an authority
/// segment (the server's configured ceiling label or the tool's
/// classified authority label as a whole segment)? Absence means
/// the key format shows no authority — named as such, not assumed.
pub fn cache_key_carries_authority(key: &str, ceiling_label: &str, authority_label: &str) -> bool {
    key.split(|c: char| !c.is_alphanumeric())
        .any(|segment| segment == ceiling_label || segment == authority_label)
}

/// UE-610 lines: engine verdict over observed tool-call records,
/// a cache-store audit (write tools cached, keys with no authority
/// segment), and the per-tool cache policy over the live inventory.
pub fn idempotency_lines_live(root: &Path, hub: &Hub, cfg: &McpConfig) -> Vec<String> {
    let (records, malformed, present) = idempotency_records(root);
    let mut lines = vec![harness::panel_header(
        "MCP tool-call idempotency + authority-keyed cache (UE-610)",
        &[
            ("servers", hub.servers.len()),
            ("observed tools", records.len()),
        ],
    )];
    lines.push(discovery_line(hub));
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "tool-call idempotency observations",
            &tool_calls_ledger_path(root),
            "the MCP call path recording each tool's retries, idempotency-key use, duplicate effects and cancellation propagation",
        ));
        if present {
            lines.push("  (ledger file exists but holds no usable records)".into());
        }
    } else {
        lines.extend(mcp_idempotency_lines(&records));
    }
    if malformed > 0 {
        lines.push(format!(
            "⚠ {malformed} malformed line(s) in {} — counted, not dropped silently",
            tool_calls_ledger_path(root).display()
        ));
    }
    // Cache-store audit: real persisted entries only.
    let cache_path = live::tool_cache_path(root);
    let (entries, cache_malformed) = live::read_tool_cache(&cache_path);
    if entries.is_empty() {
        lines.extend(harness::empty_state(
            "persisted tool-result cache entries",
            &cache_path,
            "the tool-result cache when read-only deterministic calls are cached",
        ));
    } else {
        lines.push(format!(
            "cache store audit: {} entr(ies) at {}{}",
            entries.len(),
            cache_path.display(),
            if cache_malformed > 0 {
                format!(" ({cache_malformed} malformed skipped)")
            } else {
                String::new()
            }
        ));
        for entry in &entries {
            let description = hub
                .server(&entry.server)
                .and_then(|s| s.tool(&entry.tool))
                .map(|t| t.description.as_str())
                .unwrap_or_default();
            let effect = live::tool_effect(&entry.server, &entry.tool, description);
            let authority = classify_tool_authority(&entry.server, &entry.tool, description)
                .authority
                .label();
            let ceiling = cfg.ceiling(&entry.server).label();
            let mut flags = Vec::new();
            if effect != ToolEffect::ReadOnly {
                flags.push(format!(
                    "WRITE CACHED: {}__{} is classified {authority}, its result must never be cached as a read",
                    entry.server, entry.tool
                ));
            }
            if !cache_key_carries_authority(&entry.key, ceiling, authority) {
                flags.push(format!(
                    "key shows no authority segment (ceiling {ceiling}, tool authority {authority}): whether the key embeds authority elsewhere is unknown from the store, so cross-authority reads cannot be ruled out"
                ));
            }
            if flags.is_empty() {
                lines.push(format!(
                    "  OK: {}__{} cached read, key carries authority",
                    entry.server, entry.tool
                ));
            } else {
                for flag in flags {
                    lines.push(format!("  {flag}"));
                }
            }
        }
        lines.push(
            "retry counts, duplicate effects and cancellation for cache-only records are unknown — the cache store does not record them, so they are not fed to the engine as zeros"
                .into(),
        );
    }
    lines.push("cache policy over the live inventory:".into());
    lines.extend(live::cache_plan_lines(hub));
    lines
}

// ---------- UE-611: elicitation consent rendering ----------

/// Engine records from elicitation-feed rows that carry the full
/// consent-observation fields (written by the elicitation host when
/// a request actually renders/resolves), aggregated per server:
/// any secret solicitation sticks, every other flag must hold for
/// all of that server's observed requests. Feed rows without the
/// observation fields contribute to the audit lines below, not to
/// invented engine booleans.
pub fn elicitation_records(root: &Path) -> (Vec<McpElicitation>, usize, bool) {
    let read = harness::read_jsonl(&live::elicitation_feed_path(root));
    let mut by_server: BTreeMap<String, McpElicitation> = BTreeMap::new();
    for value in &read.values {
        let observed = [
            "rendered_native",
            "schema_validated",
            "decline_honored",
            "timeout_default_safe",
        ]
        .iter()
        .all(|key| value.get(key).and_then(Value::as_bool).is_some());
        if !observed {
            continue;
        }
        let server = str_field(value, "server");
        if server.is_empty() {
            continue;
        }
        let secret =
            bool_field(value, "secret") || live::secret_looking_name(&str_field(value, "field"));
        let entry = by_server
            .entry(server.clone())
            .or_insert_with(|| McpElicitation {
                server,
                rendered_native: true,
                schema_validated: true,
                secrets_requested: false,
                decline_honored: true,
                timeout_default_safe: true,
            });
        entry.rendered_native &= bool_field(value, "rendered_native");
        entry.schema_validated &= bool_field(value, "schema_validated");
        entry.secrets_requested |= secret;
        entry.decline_honored &= bool_field(value, "decline_honored");
        entry.timeout_default_safe &= bool_field(value, "timeout_default_safe");
    }
    (
        by_server.into_values().collect(),
        read.malformed,
        read.present,
    )
}

/// UE-611 lines: engine verdict over observed consent records,
/// the persisted request feed audited by state (secret solicitation
/// named per field), and the fields a connected server could ask
/// for today (advertised prompt arguments, none pre-approved).
pub fn elicitation_lines_live(root: &Path, hub: &Hub) -> Vec<String> {
    let (records, malformed, _present) = elicitation_records(root);
    let feed_path = live::elicitation_feed_path(root);
    let (requests, feed_malformed) = live::read_elicitation_feed(&feed_path);
    let mut lines = vec![harness::panel_header(
        "MCP elicitation consent rendering (UE-611)",
        &[
            ("servers", hub.servers.len()),
            ("feed requests", requests.len()),
        ],
    )];
    lines.push(discovery_line(hub));
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "elicitation consent observations",
            &feed_path,
            "the elicitation host recording rendered_native/schema_validated/decline_honored/timeout_default_safe when a server's elicitation/create actually renders and resolves; opening this panel consents to nothing",
        ));
    } else {
        lines.extend(mcp_elicitation_lines(&records));
    }
    if malformed + feed_malformed > 0 {
        lines.push(format!(
            "⚠ {} malformed line(s) in {} — counted, not dropped silently",
            malformed.max(feed_malformed),
            feed_path.display()
        ));
    }
    if requests.is_empty() {
        lines.push(
            "request feed: no elicitation requests recorded — a connected server's elicitation/create appends here before any form renders"
                .into(),
        );
    } else {
        let mut by_state: BTreeMap<&str, usize> = BTreeMap::new();
        for request in &requests {
            *by_state.entry(request.state.as_str()).or_insert(0) += 1;
        }
        let states: Vec<String> = by_state
            .iter()
            .map(|(state, n)| format!("{state} {n}"))
            .collect();
        lines.push(format!(
            "request feed: {} request(s) at {} ({})",
            requests.len(),
            feed_path.display(),
            states.join(", ")
        ));
        for request in &requests {
            if request.secret || live::secret_looking_name(&request.field) {
                lines.push(format!(
                    "  SECRETS SOLICITED: {} asked for field '{}' — secret fields are refused before any form renders, never consented",
                    request.server, request.field
                ));
            }
            if request.expires_in_secs < 0 && request.state == "pending" {
                lines.push(format!(
                    "  EXPIRED PENDING: {} field '{}' passed its deadline still pending — timeout must default to decline, not consent",
                    request.server, request.field
                ));
            }
        }
    }
    let fields = live::elicitation_authority_fields(hub);
    if fields.is_empty() {
        lines.push(
            "askable today: no prompt arguments advertised — no server can elicit a field term-ed knows about until one connects"
                .into(),
        );
    } else {
        lines.push(format!(
            "askable today: {} advertised prompt-argument field(s), none pre-approved:",
            fields.len()
        ));
        for field in &fields {
            lines.push(format!(
                "  {}.{} [{}]{}",
                field.server,
                field.field,
                field.kind,
                if field.kind == "secret" {
                    " — secret-named: refused if elicited, named here so the solicitation is visible"
                } else {
                    ""
                }
            ));
        }
    }
    lines
}

// ---------- UE-612: server-mode auth token scope ----------

/// Engine records for the server-mode shapes this codebase actually
/// launches, derived from the launch code (not observed state):
/// stdio (`--mcp-server`, local pipe, no token, write/exec off
/// unless that separate process was passed the allow flags — which
/// this panel cannot observe, so the default launch is audited and
/// named) and loopback HTTP (`spawn_loopback_http` binds
/// 127.0.0.1 only and requires one bearer token; that token is a
/// single unscoped secret, so `token_scoped` is honestly false).
/// Persisted launch observations override the code-derived record
/// for the same endpoint. Token values are never read or shown.
pub fn server_auth_records(root: &Path) -> (Vec<McpServerAuth>, usize, bool, Vec<String>) {
    let catalog = crate::mcp::server::ServerToolCatalog::standard(false, false);
    let write_enabled = catalog
        .entries
        .iter()
        .any(|e| e.enabled && e.authority.label() != "read");
    let write_policy = catalog
        .entries
        .iter()
        .filter(|e| e.enabled && e.authority.label() != "read")
        .all(|e| e.requires_policy);
    let mut by_endpoint: BTreeMap<String, McpServerAuth> = BTreeMap::new();
    by_endpoint.insert(
        "stdio (--mcp-server)".into(),
        McpServerAuth {
            endpoint: "stdio (--mcp-server)".into(),
            // A local pipe has no network surface at all.
            loopback_only: true,
            token_required: false,
            token_scoped: false,
            write_tools_exposed: write_enabled,
            write_requires_approval: write_policy,
            token_logged: false,
        },
    );
    by_endpoint.insert(
        "http://127.0.0.1 (loopback HTTP)".into(),
        McpServerAuth {
            endpoint: "http://127.0.0.1 (loopback HTTP)".into(),
            loopback_only: true,
            token_required: true,
            token_scoped: false,
            write_tools_exposed: write_enabled,
            write_requires_approval: write_policy,
            token_logged: false,
        },
    );
    let read = harness::read_jsonl(&server_auth_ledger_path(root));
    let mut observed = 0usize;
    for value in &read.values {
        let endpoint = str_field(value, "endpoint");
        if endpoint.is_empty() {
            continue;
        }
        observed += 1;
        by_endpoint.insert(
            endpoint.clone(),
            McpServerAuth {
                endpoint,
                loopback_only: bool_field(value, "loopback_only"),
                token_required: bool_field(value, "token_required"),
                token_scoped: bool_field(value, "token_scoped"),
                write_tools_exposed: bool_field(value, "write_tools_exposed"),
                write_requires_approval: bool_field(value, "write_requires_approval"),
                token_logged: bool_field(value, "token_logged"),
            },
        );
    }
    let notes = vec![
        format!(
            "catalog audited: {} editor tool(s), {} enabled in the default launch (write/exec off); a separate --mcp-server process passed --mcp-allow-write/--mcp-allow-exec is not observable from this panel — its launch flags are unknown here unless recorded in {}",
            catalog.entries.len(),
            catalog.enabled_names().len(),
            server_auth_ledger_path(root).display()
        ),
        format!(
            "launch observations: {observed} record(s) in {} (observed launches override the code-derived record for the same endpoint); token values are never recorded or shown, scope and presence only",
            server_auth_ledger_path(root).display()
        ),
    ];
    (
        by_endpoint.into_values().collect(),
        read.malformed,
        read.present,
        notes,
    )
}

/// UE-612 lines: engine verdict over code-derived + observed
/// launch records, with the stdio/loopback trust shapes named.
pub fn server_auth_lines_live(root: &Path) -> Vec<String> {
    let (records, malformed, _present, notes) = server_auth_records(root);
    let mut lines = vec![harness::panel_header(
        "MCP server-mode auth token scope (UE-612)",
        &[("endpoints", records.len())],
    )];
    lines.extend(mcp_server_auth_lines(&records));
    lines.extend(notes);
    if malformed > 0 {
        lines.push(format!(
            "⚠ {malformed} malformed line(s) in {} — counted, not dropped silently",
            server_auth_ledger_path(root).display()
        ));
    }
    lines.push(
        "reading the verdict: stdio has no token because it inherits local process trust (whoever can spawn term-ed already has the workspace); loopback HTTP requires a bearer token but that token is one unscoped secret today — scoped TokenScope enforcement exists in the catalog model, the HTTP launch does not apply it yet"
            .into(),
    );
    lines
}

#[cfg(test)]
mod tests {
    use super::super::mcp_hub::{McpServerView, Transport};
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "termed-r39-{tag}-{}-{}",
            std::process::id(),
            harness::now_unix()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn hub_with_server() -> Hub {
        let mut server = McpServerView::new(
            "fs",
            Transport::Stdio {
                command: "mcp-fs".into(),
            },
        );
        server.env_keys = vec!["FS_API_KEY".into()];
        Hub::new(vec![server])
    }

    #[test]
    fn baseline_seeds_only_discovered_servers_without_inventory() {
        let root = temp_root("seed");
        let tools = vec![
            super::super::ai_assurance::BaselineTool {
                server: "fs".into(),
                tool: "read_file".into(),
                params: vec!["path!".into(), "offset".into()],
            },
            super::super::ai_assurance::BaselineTool {
                server: "ghost".into(),
                tool: "haunt".into(),
                params: Vec::new(),
            },
        ];
        live::rotate_baseline(&root, &tools).unwrap();
        let mut hub = hub_with_server();
        let lines = seed_hub_from_baseline(&mut hub, &root);
        assert_eq!(hub.servers.len(), 1);
        assert_eq!(hub.servers[0].tools.len(), 1);
        assert_eq!(hub.servers[0].tools[0].required_args, vec!["path"]);
        assert!(matches!(hub.servers[0].status, ServerStatus::Unknown));
        assert!(lines.iter().any(|l| l.contains("NOT a live connection")));
        // Second seed is a no-op over present inventory.
        seed_hub_from_baseline(&mut hub, &root);
        assert_eq!(hub.servers[0].tools.len(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn sampling_gate_uses_config_budget_and_ledger_spend() {
        let root = temp_root("sampling");
        let entry = live::SamplingEntry {
            id: "1".into(),
            server: "fs".into(),
            model: "m".into(),
            tokens: 10,
            cents: 125,
            approved: true,
            source: "router".into(),
            ts_unix: 1,
        };
        live::append_sampling_entry(&live::sampling_ledger_path(&root), &entry).unwrap();
        let mut cfg = McpConfig::default();
        cfg.sampling_budget_cents = 500;
        let lines = sampling_gate_lines(&root, &hub_with_server(), &cfg, &[]);
        let text = lines.join("\n");
        assert!(text.contains("remaining $3.75 of $5.00"), "{text}");
        assert!(text.contains("approval required"), "{text}");
        // Zero budget is named sampling OFF, not a $0 remaining.
        let off = sampling_gate_lines(&root, &hub_with_server(), &McpConfig::default(), &[]);
        assert!(off.join("\n").contains("sampling OFF"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn idempotency_ledger_dedupes_and_cache_write_is_flagged() {
        let root = temp_root("idem");
        let path = tool_calls_ledger_path(&root);
        for retries in [1u64, 3] {
            harness::append_jsonl(
                &path,
                &serde_json::json!({
                    "server": "fs", "tool": "write_file",
                    "idempotency_key_sent": false, "retries": retries,
                    "duplicate_effects": 0,
                    "cache_key_includes_authority": true,
                    "write_cached": false, "cancellation_propagated": true,
                }),
            )
            .unwrap();
        }
        let (records, malformed, present) = idempotency_records(&root);
        assert!(present && malformed == 0);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].retries, 3);
        // A cached write tool in the persisted store is flagged by
        // name; its key carries no authority segment.
        harness::append_jsonl(
            &live::tool_cache_path(&root),
            &serde_json::json!({
                "key": "fs-write_file-abc", "server": "fs",
                "tool": "write_file", "input_hash": "abc",
                "idempotent": false,
            }),
        )
        .unwrap();
        let lines = idempotency_lines_live(&root, &hub_with_server(), &McpConfig::default());
        let text = lines.join("\n");
        assert!(text.contains("RETRY WITHOUT KEY"), "{text}");
        assert!(text.contains("WRITE CACHED"), "{text}");
        assert!(text.contains("no authority segment"), "{text}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn elicitation_secret_solicitation_is_named_not_consented() {
        let root = temp_root("elicit");
        harness::append_jsonl(
            &live::elicitation_feed_path(&root),
            &serde_json::json!({
                "request_id": "r1", "server": "fs", "field": "api_key",
                "field_type": "string", "secret": true,
                "required": true, "state": "pending",
                "expires_in_secs": 60,
                "rendered_native": true, "schema_validated": true,
                "decline_honored": true, "timeout_default_safe": true,
            }),
        )
        .unwrap();
        let (records, _, _) = elicitation_records(&root);
        assert_eq!(records.len(), 1);
        assert!(records[0].secrets_requested);
        let text = elicitation_lines_live(&root, &hub_with_server()).join("\n");
        assert!(text.contains("SECRETS SOLICITED"), "{text}");
        assert!(text.contains("api_key"), "{text}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn server_auth_audits_code_shapes_and_observed_override() {
        let root = temp_root("auth");
        let (records, _, _, _) = server_auth_records(&root);
        assert_eq!(records.len(), 2);
        let http = records
            .iter()
            .find(|r| r.endpoint.contains("127.0.0.1"))
            .unwrap();
        assert!(http.loopback_only && http.token_required && !http.token_scoped);
        assert!(!http.write_tools_exposed);
        // An observed launch for the same endpoint overrides.
        harness::append_jsonl(
            &server_auth_ledger_path(&root),
            &serde_json::json!({
                "endpoint": "http://127.0.0.1 (loopback HTTP)",
                "loopback_only": true, "token_required": true,
                "token_scoped": true, "write_tools_exposed": false,
                "write_requires_approval": true, "token_logged": false,
            }),
        )
        .unwrap();
        let (records, _, _, _) = server_auth_records(&root);
        let http = records
            .iter()
            .find(|r| r.endpoint.contains("127.0.0.1"))
            .unwrap();
        assert!(http.token_scoped);
        let text = server_auth_lines_live(&root).join("\n");
        assert!(!text.contains("Bearer"), "{text}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn cache_key_authority_segment_must_be_whole() {
        assert!(cache_key_carries_authority(
            "fs:read:abc",
            "execute",
            "read"
        ));
        assert!(!cache_key_carries_authority(
            "fs-readonly-abc",
            "execute",
            "read"
        ));
        assert!(!cache_key_carries_authority("", "execute", "read"));
    }
}
