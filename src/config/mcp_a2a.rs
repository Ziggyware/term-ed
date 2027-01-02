//! MCP authority/server policy and A2A peer/contract configuration.
#[allow(unused_imports)]
use super::*;

/// MCP authority ceiling per server (RP-06 lattice levels). Mirrors
/// `core::research::Authority` as a serializable config value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthorityCeiling {
    Read,
    Draft,
    Write,
    /// Default: matches the lattice's unknown-tool scrutiny level, so
    /// existing servers keep working until the user tightens them.
    #[default]
    Execute,
    Delegate,
    Payment,
}

impl AuthorityCeiling {
    pub fn label(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Draft => "draft",
            Self::Write => "write",
            Self::Execute => "execute",
            Self::Delegate => "delegate",
            Self::Payment => "payment",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Read => Self::Draft,
            Self::Draft => Self::Write,
            Self::Write => Self::Execute,
            Self::Execute => Self::Delegate,
            Self::Delegate => Self::Payment,
            Self::Payment => Self::Read,
        }
    }
    pub fn to_authority(self) -> crate::core::research::Authority {
        use crate::core::research::Authority as A;
        match self {
            Self::Read => A::Read,
            Self::Draft => A::Draft,
            Self::Write => A::Write,
            Self::Execute => A::Execute,
            Self::Delegate => A::Delegate,
            Self::Payment => A::Payment,
        }
    }
}

/// Persisted per-server MCP policy, keyed by discovered server name.
/// Servers not listed use the defaults (enabled, execute ceiling,
/// global sampling budget).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpServerConfig {
    pub enabled: bool,
    pub authority_ceiling: AuthorityCeiling,
    /// Tool names (un-namespaced) disabled on this server.
    pub disabled_tools: Vec<String>,
    /// Per-server sampling budget override; `None` = global budget.
    pub sampling_budget_cents: Option<u64>,
}

impl Default for McpServerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            authority_ceiling: AuthorityCeiling::default(),
            disabled_tools: Vec::new(),
            sampling_budget_cents: None,
        }
    }
}

/// MCP policy: per-server enable/authority/tool choices plus the
/// sampling gate. Persisted here so panel choices survive restarts
/// (the hub view alone was runtime-only).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpConfig {
    pub servers: std::collections::BTreeMap<String, McpServerConfig>,
    /// Global per-server sampling budget (cents); 0 = sampling off.
    pub sampling_budget_cents: u64,
    pub sampling_require_approval: bool,
    /// Sampling model allowlist; empty = any model.
    pub sampling_allowed_models: Vec<String>,
    /// MCP call trace entries retained in the panel log.
    pub trace_log_capacity: usize,
    /// Sampling cost estimate rate (cents per 1k tokens) so cent
    /// budgets bind on paid providers; 0 = free/local provider.
    #[serde(default)]
    pub sampling_cents_per_1k_tokens: u64,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            servers: std::collections::BTreeMap::new(),
            sampling_budget_cents: 0,
            sampling_require_approval: true,
            sampling_allowed_models: Vec::new(),
            trace_log_capacity: 200,
            sampling_cents_per_1k_tokens: 0,
        }
    }
}

impl McpConfig {
    pub fn server(&self, name: &str) -> McpServerConfig {
        self.servers.get(name).cloned().unwrap_or_default()
    }
    pub fn server_enabled(&self, name: &str) -> bool {
        self.server(name).enabled
    }
    pub fn tool_enabled(&self, server: &str, tool: &str) -> bool {
        let cfg = self.server(server);
        cfg.enabled && !cfg.disabled_tools.iter().any(|t| t == tool)
    }
    pub fn ceiling(&self, server: &str) -> AuthorityCeiling {
        self.server(server).authority_ceiling
    }
    pub fn sampling_budget_for(&self, server: &str) -> u64 {
        self.server(server)
            .sampling_budget_cents
            .unwrap_or(self.sampling_budget_cents)
    }
    /// The sampling policy this config authorizes. Consumption: app
    /// state seeds `mcp_sampling` from this at startup and on save;
    /// the snapshot already renders the effective policy from here.
    pub fn sampling_policy(&self) -> crate::core::mcp_hub::SamplingPolicy {
        crate::core::mcp_hub::SamplingPolicy {
            per_server_budget_cents: self.sampling_budget_cents,
            spent: Vec::new(),
            require_approval: self.sampling_require_approval,
            allowed_models: self.sampling_allowed_models.clone(),
        }
    }
    /// Overlay persisted choices onto a discovered hub view: disabled
    /// servers/tools stay disabled across refreshes and restarts.
    /// Consumption: `mcp_hub_refresh` in app.rs (snapshot applies it
    /// for display today).
    pub fn apply_to_hub(&self, hub: &mut crate::core::mcp_hub::Hub) {
        for server in &mut hub.servers {
            if let Some(cfg) = self.servers.get(&server.name) {
                server.enabled = cfg.enabled;
                for tool in &cfg.disabled_tools {
                    if !server.disabled_tools.contains(tool) {
                        server.disabled_tools.push(tool.clone());
                    }
                }
            }
        }
    }
    pub fn toggle_server(&mut self, name: &str) -> bool {
        let cfg = self.servers.entry(name.to_string()).or_default();
        cfg.enabled = !cfg.enabled;
        cfg.enabled
    }
    pub fn toggle_tool(&mut self, server: &str, tool: &str) -> bool {
        let cfg = self.servers.entry(server.to_string()).or_default();
        if let Some(pos) = cfg.disabled_tools.iter().position(|t| t == tool) {
            cfg.disabled_tools.remove(pos);
            true
        } else {
            cfg.disabled_tools.push(tool.to_string());
            false
        }
    }
    pub fn cycle_ceiling(&mut self, name: &str) -> AuthorityCeiling {
        let cfg = self.servers.entry(name.to_string()).or_default();
        cfg.authority_ceiling = cfg.authority_ceiling.next();
        cfg.authority_ceiling
    }
    /// Cycle a server's sampling override: global -> $1 -> $5 -> $25
    /// -> $0 (off) -> global.
    pub fn cycle_sampling_budget(&mut self, name: &str) -> Option<u64> {
        let cfg = self.servers.entry(name.to_string()).or_default();
        cfg.sampling_budget_cents = match cfg.sampling_budget_cents {
            None => Some(100),
            Some(100) => Some(500),
            Some(500) => Some(2500),
            Some(2500) => Some(0),
            // Explicit 0 (off even if the global budget rises) wraps
            // back to inheriting the global budget.
            Some(_) => None,
        };
        cfg.sampling_budget_cents
    }
}

/// One A2A peer (remote agent) the user has configured. The agent
/// card fields are what the peer advertises; `endpoint` is where its
/// A2A JSON-RPC surface lives. No credentials are stored here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct A2aPeerConfig {
    pub id: String,
    pub name: String,
    pub endpoint: String,
    pub enabled: bool,
    pub authority_ceiling: AuthorityCeiling,
    /// Advertised skills from the peer's agent card.
    pub skills: Vec<String>,
    /// OAuth client-credentials token endpoint; empty = no OAuth.
    #[serde(default)]
    pub oauth_token_endpoint: String,
    /// Env var NAMES holding OAuth client id/secret (never values).
    #[serde(default)]
    pub oauth_client_id_env: String,
    #[serde(default)]
    pub oauth_client_secret_env: String,
}

impl Default for A2aPeerConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            endpoint: String::new(),
            enabled: true,
            authority_ceiling: AuthorityCeiling::Draft,
            skills: Vec::new(),
            oauth_token_endpoint: String::new(),
            oauth_client_id_env: String::new(),
            oauth_client_secret_env: String::new(),
        }
    }
}

/// Defaults stamped onto every new delegation contract.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContractDefaults {
    /// Wall-clock deadline for the contracted task; 0 = none.
    pub deadline_secs: u64,
    /// May the contracted agent subdelegate further?
    pub allow_subdelegation: bool,
    /// Human approval required before execution begins.
    pub require_approval: bool,
    /// Deepest delegation chain under a contract.
    pub max_depth: usize,
    pub budget_tokens: u64,
    pub budget_cost_cents: u64,
}

impl Default for ContractDefaults {
    fn default() -> Self {
        Self {
            deadline_secs: 3600,
            allow_subdelegation: false,
            require_approval: true,
            max_depth: 2,
            budget_tokens: 500_000,
            budget_cost_cents: 250,
        }
    }
}

/// A2A policy: configured peers + contract defaults. Consumption:
/// delegation host lists `enabled_peers` as delegate targets and
/// stamps contracts via [`A2aConfig::new_contract`]; deadline and
/// subdelegation enforcement live with the host (AgentContract has
/// no deadline field yet — coordinator note).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct A2aConfig {
    pub peers: Vec<A2aPeerConfig>,
    pub contract: ContractDefaults,
    /// Mount the loopback A2A socket listener at app start
    /// (127.0.0.1 only; start/stop also from the A2A panel).
    #[serde(default)]
    pub listener_enabled: bool,
    /// Listener port; 0 = ephemeral (endpoint shown in the panel).
    #[serde(default)]
    pub listener_port: u16,
    /// Deliver task updates to peer-registered push webhooks.
    #[serde(default = "default_true")]
    pub push_notifications: bool,
}

fn default_true() -> bool {
    true
}

impl Default for A2aConfig {
    fn default() -> Self {
        Self {
            peers: Vec::new(),
            contract: ContractDefaults::default(),
            listener_enabled: false,
            listener_port: 0,
            push_notifications: true,
        }
    }
}

impl A2aConfig {
    pub fn enabled_peers(&self) -> Vec<&A2aPeerConfig> {
        self.peers.iter().filter(|p| p.enabled).collect()
    }
    pub fn toggle_peer(&mut self, id: &str) -> Option<bool> {
        let peer = self.peers.iter_mut().find(|p| p.id == id)?;
        peer.enabled = !peer.enabled;
        Some(peer.enabled)
    }
    pub fn cycle_peer_ceiling(&mut self, id: &str) -> Option<AuthorityCeiling> {
        let peer = self.peers.iter_mut().find(|p| p.id == id)?;
        peer.authority_ceiling = peer.authority_ceiling.next();
        Some(peer.authority_ceiling)
    }
    /// A contract pre-stamped with the configured budget and the
    /// approval/deadline terms as verification criteria text (the
    /// structured fields land when AgentContract grows them).
    pub fn new_contract(
        &self,
        id: impl Into<String>,
        agent_id: impl Into<String>,
        title: impl Into<String>,
    ) -> crate::core::agent_roster::AgentContract {
        let d = &self.contract;
        let mut criteria = Vec::new();
        if d.require_approval {
            criteria.push("human approval required before execution".to_string());
        }
        if d.deadline_secs > 0 {
            criteria.push(format!("deadline {}s from approval", d.deadline_secs));
        }
        criteria.push(if d.allow_subdelegation {
            format!("subdelegation allowed to depth {}", d.max_depth)
        } else {
            "no subdelegation".to_string()
        });
        crate::core::agent_roster::AgentContract::new(id, agent_id, title)
            .with_budget(crate::core::agent_roster::AgentBudget::new(
                d.budget_tokens,
                d.budget_cost_cents,
            ))
            .with_verification_criteria(criteria)
    }
    pub(super) fn validate(&self) -> Result<()> {
        let mut ids = std::collections::BTreeSet::new();
        for peer in &self.peers {
            if peer.id.trim().is_empty() || !ids.insert(peer.id.clone()) {
                bail!("A2A peer ids must be non-empty and unique");
            }
            if !(peer.endpoint.starts_with("https://") || peer.endpoint.starts_with("http://")) {
                bail!(
                    "A2A peer {} endpoint must start with http:// or https://",
                    peer.id
                );
            }
        }
        for peer in &self.peers {
            let parts = [
                !peer.oauth_token_endpoint.trim().is_empty(),
                !peer.oauth_client_id_env.trim().is_empty(),
                !peer.oauth_client_secret_env.trim().is_empty(),
            ];
            if parts.iter().any(|set| *set) && !parts.iter().all(|set| *set) {
                bail!(
                    "A2A peer {} OAuth needs token endpoint + both credential env names, or none",
                    peer.id
                );
            }
        }
        if !(1..=8).contains(&self.contract.max_depth) {
            bail!("A2A contract max_depth must be 1–8");
        }
        Ok(())
    }
}


#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn mcp_policy_persists_and_overlays_hub() {
        use crate::core::mcp_hub::{Hub, McpServerView, Transport};
        let mut mcp = McpConfig::default();
        assert!(mcp.server_enabled("fs"));
        assert!(!mcp.toggle_server("fs"));
        assert!(!mcp.toggle_tool("fs", "write_file"));
        assert_eq!(mcp.cycle_ceiling("fs"), AuthorityCeiling::Delegate);
        assert_eq!(mcp.cycle_sampling_budget("fs"), Some(100));
        assert_eq!(mcp.sampling_budget_for("fs"), 100);
        assert_eq!(mcp.sampling_budget_for("other"), 0);
        let mut hub = Hub::new(vec![McpServerView::new(
            "fs",
            Transport::Stdio {
                command: "mcp-fs".into(),
            },
        )]);
        mcp.apply_to_hub(&mut hub);
        assert!(!hub.servers[0].enabled);
        assert_eq!(hub.servers[0].disabled_tools, vec!["write_file"]);
        let policy = mcp.sampling_policy();
        assert!(policy.require_approval);
        assert_eq!(policy.per_server_budget_cents, 0);
    }

    #[test]
    fn a2a_contract_defaults_stamp_contracts() {
        let mut a2a = A2aConfig::default();
        let contract = a2a.new_contract("c1", "worker", "do the thing");
        assert_eq!(contract.budget.max_tokens, 500_000);
        assert!(
            contract
                .verification_criteria
                .iter()
                .any(|c| c.contains("no subdelegation"))
        );
        a2a.peers.push(A2aPeerConfig {
            id: "p".into(),
            endpoint: "ftp://nope".into(),
            ..Default::default()
        });
        assert!(a2a.validate().is_err());
    }
    #[test]
    fn a2a_listener_settings_default_off_and_cycle() {
        let mut ai = AiConfig::default();
        assert!(!ai.a2a.listener_enabled);
        assert!(ai.a2a.push_notifications);
        assert!(ai.rows().iter().any(|r| r.id == "a2a_listener"));
        assert!(ai.cycle("a2a_listener"));
        assert!(ai.a2a.listener_enabled);
        assert!(ai.cycle("a2a_push"));
        assert!(!ai.a2a.push_notifications);
        // Old settings JSON without the new fields still parses.
        let back: A2aConfig = serde_json::from_str("{}").unwrap();
        assert!(back.push_notifications);
    }

}
