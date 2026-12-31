//! AuthorityLattice enforcement for the live MCP hub: every tool is
//! classified at connect time (annotations + heuristics, config overrides
//! win), registered in `core::research::AuthorityLattice`, and authorized
//! before every call. Default ceiling is `Execute`: read/draft/write/
//! execute tools run under the existing per-call permission gate (which
//! counts as policy approval), while `Delegate`/`Payment` tools are
//! denied until the user explicitly raises the ceiling. Every decision
//! lands in the lattice decision log, exposed to both surfaces.

use serde_json::Value;

use crate::core::mcp_hub::{
    AuthorityLevel, AuthorityOverride, SamplingLedger, SamplingPolicy, resolve_authority,
};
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
        self.classified.retain(|(n, _, _)| n != &name);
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


// ---------- UE-387: sampling routed through the AuthorityLattice ----------

/// Why a sampling request was denied, typed so surfaces can render the
/// exact gate instead of parsing an error string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SamplingDenyReason {
    /// No provider callback installed; sampling is not enabled at all.
    NoProvider,
    /// The user approver refused (or approval is required and absent).
    ApprovalMissing,
    /// Requested model is outside the policy allowlist.
    ModelNotAllowed { model: String },
    /// Cent budget for this server cannot cover the estimate.
    BudgetExceeded {
        est_cents: u64,
        remaining_cents: u64,
    },
    /// Token ledger cap for this server cannot cover the estimate
    /// (cap 0 = sampling not granted to this server).
    TokenBudgetExceeded {
        est_tokens: u64,
        remaining_tokens: u64,
    },
    /// Classified authority exceeds the lattice ceiling and no scoped
    /// sampling grant (approval + covering budgets) was presented.
    CeilingExceeded {
        required: AuthorityLevel,
        ceiling: AuthorityLevel,
    },
}

impl SamplingDenyReason {
    pub fn label(&self) -> String {
        match self {
            Self::NoProvider => "sampling not enabled: no provider installed".into(),
            Self::ApprovalMissing => "sampling requires user approval".into(),
            Self::ModelNotAllowed { model } => {
                format!("sampling model {model} is not in the allowlist")
            }
            Self::BudgetExceeded {
                est_cents,
                remaining_cents,
            } => format!(
                "sampling budget exceeded: estimated {est_cents}c but only {remaining_cents}c remains"
            ),
            Self::TokenBudgetExceeded {
                est_tokens,
                remaining_tokens,
            } => format!(
                "sampling token budget exceeded: estimated {est_tokens} but only {remaining_tokens} remains"
            ),
            Self::CeilingExceeded { required, ceiling } => format!(
                "sampling classified {} exceeds authority ceiling {} without a scoped grant",
                required.label(),
                ceiling.label()
            ),
        }
    }
}

/// Inputs to one composed sampling authorization. Estimates are computed
/// by the host before any provider is touched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SamplingGateInput {
    pub server: String,
    pub model: String,
    pub est_tokens: u64,
    pub est_cents: u64,
    /// The deterministic user approver accepted this exact request.
    pub approved: bool,
    pub provider_installed: bool,
}

/// Outcome of [`AuthorityGate::authorize_sampling`]: verdict, the
/// authority class the request was classified into, and the exact line
/// appended to the lattice decision log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SamplingDecision {
    pub allowed: bool,
    pub classification: AuthorityLevel,
    pub deny: Option<SamplingDenyReason>,
    pub log_line: String,
}

impl SamplingDecision {
    pub fn report(&self) -> String {
        match &self.deny {
            None => format!(
                "sampling allowed (classified {})",
                self.classification.label()
            ),
            Some(reason) => format!(
                "sampling denied (classified {}): {}",
                self.classification.label(),
                reason.label()
            ),
        }
    }
    pub fn lines(&self) -> Vec<String> {
        vec![self.report(), format!("  {}", self.log_line)]
    }
}

impl AuthorityGate {
    /// Classify a sampling request: a server delegating inference to
    /// term-ed is `Delegate`; when the estimate spends real money it is
    /// `Payment`. Classification never drops below `Delegate` — a server
    /// cannot talk its way into read-level scrutiny by asking nicely.
    pub fn classify_sampling(&self, est_cents: u64) -> AuthorityLevel {
        if est_cents > 0 {
            AuthorityLevel::Payment
        } else {
            AuthorityLevel::Delegate
        }
    }

    /// Compose every sampling gate in one decision, in order: provider
    /// installed, approval, model allowlist, cent budget, token ledger,
    /// then the lattice ceiling. The ceiling is satisfied either by a
    /// covering ceiling or by a *scoped grant* — this exact request was
    /// user-approved and both budgets cover it — which is how a granted
    /// sampling budget authorizes Delegate/Payment-class inference for
    /// one server without raising the global ceiling. Every call,
    /// allow or deny, appends one entry to the lattice decision log and
    /// registers the classification for display.
    pub fn authorize_sampling(
        &mut self,
        input: &SamplingGateInput,
        policy: &SamplingPolicy,
        ledger: &SamplingLedger,
    ) -> SamplingDecision {
        let classification = self.classify_sampling(input.est_cents);
        let deny = if !input.provider_installed {
            Some(SamplingDenyReason::NoProvider)
        } else if policy.require_approval && !input.approved {
            Some(SamplingDenyReason::ApprovalMissing)
        } else if !policy.allowed_models.is_empty()
            && !policy.allowed_models.iter().any(|m| m == &input.model)
        {
            Some(SamplingDenyReason::ModelNotAllowed {
                model: input.model.clone(),
            })
        } else if input.est_cents > policy.remaining(&input.server) {
            Some(SamplingDenyReason::BudgetExceeded {
                est_cents: input.est_cents,
                remaining_cents: policy.remaining(&input.server),
            })
        } else if ledger.authorize(&input.server, input.est_tokens).is_err() {
            Some(SamplingDenyReason::TokenBudgetExceeded {
                est_tokens: input.est_tokens,
                remaining_tokens: ledger
                    .per_server_token_cap
                    .saturating_sub(ledger.used_for(&input.server)),
            })
        } else if classification > self.ceiling && !input.approved {
            // No scoped grant: an unapproved request (only reachable
            // when policy does not require approval) is still bounded
            // by the lattice ceiling.
            Some(SamplingDenyReason::CeilingExceeded {
                required: classification,
                ceiling: self.ceiling,
            })
        } else {
            None
        };
        let allowed = deny.is_none();
        let scoped_grant = allowed && classification > self.ceiling;
        let log_line = format!(
            "{}__sampling/createMessage authority={} ceiling={} approved={} est_tokens={} est_cents={} -> {}{}",
            input.server,
            classification.label(),
            self.ceiling.label(),
            input.approved,
            input.est_tokens,
            input.est_cents,
            if allowed { "allow" } else { "deny" },
            if scoped_grant { " (scoped grant)" } else { "" }
        );
        self.lattice.register(ToolAuthority {
            server: input.server.clone(),
            tool: "sampling/createMessage".to_string(),
            authority: to_research(classification),
            requires_policy_approval: true,
        });
        let display = namespaced(&input.server, "sampling/createMessage");
        self.classified.retain(|(n, _, _)| n != &display);
        self.classified.push((display, classification, true));
        self.lattice.decision_log.push(log_line.clone());
        SamplingDecision {
            allowed,
            classification,
            deny,
            log_line,
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn payment_denied_under_default_ceiling() {
        let mut gate = AuthorityGate::default();
        gate.register_tool(
            "pay",
            "charge_card",
            "Charge a card",
            Some(&json!({"readOnlyHint": true})),
        );
        assert_eq!(
            gate.level_of("pay__charge_card"),
            Some(AuthorityLevel::Payment)
        );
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
        let (overrides, _) = AuthorityGate::overrides_from_config(&json!({"fs__read": "read"}));
        assert_eq!(overrides.len(), 1);
    }

    #[test]
    fn sampling_scoped_grant_and_typed_denies() {
        let mut gate = AuthorityGate::default(); // ceiling Execute
        let policy = SamplingPolicy::new(500, true);
        let ledger = SamplingLedger {
            per_server_token_cap: 10_000,
            ..Default::default()
        };
        let input = |approved: bool, est_cents: u64| SamplingGateInput {
            server: "fs".into(),
            model: "fast".into(),
            est_tokens: 100,
            est_cents,
            approved,
            provider_installed: true,
        };
        // Paid sampling classifies Payment; approval + budgets = scoped
        // grant under the Execute ceiling.
        let decision = gate.authorize_sampling(&input(true, 50), &policy, &ledger);
        assert!(decision.allowed);
        assert_eq!(decision.classification, AuthorityLevel::Payment);
        assert!(decision.log_line.contains("scoped grant"));
        // Free sampling classifies Delegate.
        assert_eq!(gate.classify_sampling(0), AuthorityLevel::Delegate);
        // Typed denies: approval, budget, token ledger, no provider.
        let denied = gate.authorize_sampling(&input(false, 50), &policy, &ledger);
        assert_eq!(denied.deny, Some(SamplingDenyReason::ApprovalMissing));
        let denied = gate.authorize_sampling(&input(true, 9999), &policy, &ledger);
        assert!(matches!(
            denied.deny,
            Some(SamplingDenyReason::BudgetExceeded { .. })
        ));
        let denied =
            gate.authorize_sampling(&input(true, 50), &policy, &SamplingLedger::default());
        assert!(matches!(
            denied.deny,
            Some(SamplingDenyReason::TokenBudgetExceeded { .. })
        ));
        let mut no_provider = input(true, 0);
        no_provider.provider_installed = false;
        assert_eq!(
            gate.authorize_sampling(&no_provider, &policy, &ledger).deny,
            Some(SamplingDenyReason::NoProvider)
        );
        // Every decision landed in the lattice log.
        assert_eq!(gate.decision_log().len(), 5);
        assert!(gate.summary_lines()[1].contains("sampling"));
    }
}
