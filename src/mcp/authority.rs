//! AuthorityLattice enforcement for the live MCP hub: every tool is
//! classified at connect time (annotations + heuristics, config overrides
//! win), registered in `core::research::AuthorityLattice`, and authorized
//! before every call. Default ceiling is `Execute`: read/draft/write/
//! execute tools run under the existing per-call permission gate (which
//! counts as policy approval), while `Delegate`/`Payment` tools are
//! denied until the user explicitly raises the ceiling. Every decision
//! lands in the lattice decision log, exposed to both surfaces.

use serde_json::Value;

use crate::core::mcp_hub::{AuthorityLevel, AuthorityOverride, resolve_authority};
use crate::core::research::{Authority, AuthorityLattice, ToolAuthority};
use crate::mcp::client::namespaced;

pub fn to_research(level: AuthorityLevel) -> Authority {
    match level {
        AuthorityLevel::Read => Authority::Read,
        AuthorityLevel::Draft => Authority::Draft,
        AuthorityLevel::Write => Authority::Write,
        AuthorityLevel::Execute => Authority::Execute,
        AuthorityLevel::Delegate => Authority::Delegate,
        AuthorityLevel::Payment => Authority::Payment,
    }
}

pub struct AuthorityGate {
    lattice: AuthorityLattice,
    ceiling: AuthorityLevel,
    overrides: Vec<AuthorityOverride>,
    /// namespaced name -> (level, requires_policy), for display.
    classified: Vec<(String, AuthorityLevel, bool)>,
}

impl Default for AuthorityGate {
    fn default() -> Self {
        Self {
            lattice: AuthorityLattice::default(),
            ceiling: AuthorityLevel::Execute,
            overrides: Vec::new(),
            classified: Vec::new(),
        }
    }
}

impl AuthorityGate {
    pub fn new(ceiling: AuthorityLevel, overrides: Vec<AuthorityOverride>) -> Self {
        Self {
            ceiling,
            overrides,
            ..Self::default()
        }
    }

    /// Parse overrides from config JSON: either an array of
    /// `"pattern=level[!]"` strings or an object `{pattern: "level"}`.
    /// Unparseable entries are skipped and reported, never fatal.
    pub fn overrides_from_config(config: &Value) -> (Vec<AuthorityOverride>, Vec<String>) {
        let mut out = Vec::new();
        let mut errors = Vec::new();
        match config {
            Value::Array(items) => {
                for item in items {
                    match item.as_str().and_then(AuthorityOverride::parse) {
                        Some(o) => out.push(o),
                        None => errors.push(format!("bad authority override: {item}")),
                    }
                }
            }
            Value::Object(map) => {
                for (pattern, level) in map {
                    let text = format!("{pattern}={}", level.as_str().unwrap_or_default());
                    match AuthorityOverride::parse(&text) {
                        Some(o) => out.push(o),
                        None => errors.push(format!("bad authority override: {text}")),
                    }
                }
            }
            Value::Null => {}
            other => errors.push(format!("authority overrides must be array/object: {other}")),
        }
        (out, errors)
    }

    pub fn set_ceiling(&mut self, ceiling: AuthorityLevel) {
        self.ceiling = ceiling;
    }
    pub fn ceiling(&self) -> AuthorityLevel {
        self.ceiling
    }

    /// Classify + register one server's tools. `annotations` is the raw
    /// MCP `annotations` object when the server sent one.
    pub fn register_tool(
        &mut self,
        server: &str,
        tool: &str,
        description: &str,
        annotations: Option<&Value>,
    ) -> AuthorityLevel {
        let hint = |key: &str| {
            annotations
                .and_then(|a| a.get(key))
                .and_then(Value::as_bool)
        };
        let name = namespaced(server, tool);
        let (level, requires_policy) = resolve_authority(
            &self.overrides,
            &name,
            tool,
            description,
            hint("readOnlyHint"),
            hint("destructiveHint"),
        );
        self.lattice.register(ToolAuthority {
            server: server.to_string(),
            tool: tool.to_string(),
            authority: to_research(level),
            requires_policy_approval: requires_policy,
        });
        // NOTE: lattice keys by raw `server__tool`; namespaced() folds
        // characters, so authorize() must use the same raw join. Keep the
        // display list under the folded name the agent actually calls.
        self.classified
            .retain(|(n, _, _)| n != &name);
        self.classified.push((name, level, requires_policy));
        level
    }

    /// Authorize one call. `policy_approved` is the deterministic gate
    /// outside the model (the per-call user permission prompt).
    pub fn authorize(
        &mut self,
        server: &str,
        tool: &str,
        policy_approved: bool,
    ) -> Result<AuthorityLevel, String> {
        // Lattice key is the raw join used at registration.
        let key = format!("{server}__{tool}");
        self.lattice
            .authorize(&key, to_research(self.ceiling), policy_approved)?;
        Ok(self
            .classified
            .iter()
            .find(|(n, _, _)| n == &namespaced(server, tool))
            .map(|(_, level, _)| *level)
            .unwrap_or(AuthorityLevel::Execute))
    }

    pub fn level_of(&self, namespaced_name: &str) -> Option<AuthorityLevel> {
        self.classified
            .iter()
            .find(|(n, _, _)| n == namespaced_name)
            .map(|(_, level, _)| *level)
    }

    pub fn decision_log(&self) -> &[String] {
        &self.lattice.decision_log
    }

    pub fn summary_lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "authority ceiling: {} ({} tools classified, {} decisions)",
            self.ceiling.label(),
            self.classified.len(),
            self.lattice.decision_log.len()
        )];
        for (name, level, policy) in &self.classified {
            lines.push(format!(
                "  {name}: {}{}",
                level.label(),
                if *policy { " (policy approval)" } else { "" }
            ));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn payment_denied_under_default_ceiling() {
        let mut gate = AuthorityGate::default();
        gate.register_tool("pay", "charge_card", "Charge a card", Some(&json!({"readOnlyHint": true})));
        assert_eq!(gate.level_of("pay__charge_card"), Some(AuthorityLevel::Payment));
        assert!(gate.authorize("pay", "charge_card", true).is_err());
        gate.set_ceiling(AuthorityLevel::Payment);
        assert!(gate.authorize("pay", "charge_card", false).is_err()); // policy still required
        assert!(gate.authorize("pay", "charge_card", true).is_ok());
        assert_eq!(gate.decision_log().len(), 3);
    }

    #[test]
    fn read_tool_needs_no_policy() {
        let mut gate = AuthorityGate::default();
        gate.register_tool("fs", "read_file", "Read a file", None);
        assert!(gate.authorize("fs", "read_file", false).is_ok());
    }

    #[test]
    fn overrides_from_config_shapes() {
        let (overrides, errors) =
            AuthorityGate::overrides_from_config(&json!(["fs__delete=write!", "bogus"]));
        assert_eq!(overrides.len(), 1);
        assert_eq!(errors.len(), 1);
        let (overrides, _) =
            AuthorityGate::overrides_from_config(&json!({"fs__read": "read"}));
        assert_eq!(overrides.len(), 1);
    }
}
