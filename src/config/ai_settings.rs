//! The whole AI policy block and its shared settings-row model.
#[allow(unused_imports)]
use super::*;

/// The whole AI policy block (`agent.ai` in settings JSON).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    pub autonomy: AutonomyConfig,
    pub verification: VerificationConfig,
    pub budget: BudgetConfig,
    pub trajectory: TrajectoryConfig,
    pub context: ContextConfig,
    pub mcp: McpConfig,
    pub a2a: A2aConfig,
}

/// One row of the shared AI-settings model both surfaces render.
/// `id` is the stable key [`AiConfig::cycle`] acts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiSettingRow {
    pub id: &'static str,
    pub group: &'static str,
    pub label: String,
    pub value: String,
    pub hint: &'static str,
}

pub(super) fn on_off(on: bool) -> String {
    if on { "on".into() } else { "off".into() }
}

pub(super) fn cap_label(value: u64, unit: &str) -> String {
    if value == 0 {
        "uncapped".into()
    } else {
        format!("{value} {unit}")
    }
}

impl AiConfig {
    pub fn validate(&self) -> Result<()> {
        self.verification.validate()?;
        self.trajectory.validate()?;
        self.a2a.validate()?;
        if !(1_000..=1_000_000).contains(&self.context.budget_chars) {
            bail!("Context budget must be 1000–1000000 chars");
        }
        if self.mcp.trace_log_capacity > 10_000 {
            bail!("MCP trace log capacity must be at most 10000");
        }
        Ok(())
    }

    /// Apply an autonomy preset: routing mode + trajectory strictness
    /// move together (the task-oriented knob).
    pub fn apply_autonomy_preset(&mut self, preset: AutonomyPreset) {
        self.autonomy.preset = preset;
        match preset {
            AutonomyPreset::Cautious => {
                self.autonomy.mode = AutonomyMode::AgentlessFirst;
                self.trajectory.max_patch_oscillations = 2;
                self.trajectory.max_steps_since_milestone = 12;
                self.trajectory.max_repeated_observations = 2;
                self.trajectory.budget_ask_fraction = 0.7;
            }
            AutonomyPreset::Balanced => {
                self.autonomy.mode = AutonomyMode::LeastNecessary;
                self.trajectory = TrajectoryConfig {
                    enabled: self.trajectory.enabled,
                    ..TrajectoryConfig::default()
                };
            }
            AutonomyPreset::Autonomous => {
                self.autonomy.mode = AutonomyMode::SingleAgent;
                self.trajectory.max_patch_oscillations = 5;
                self.trajectory.max_steps_since_milestone = 50;
                self.trajectory.max_repeated_observations = 5;
                self.trajectory.budget_ask_fraction = 0.95;
            }
            AutonomyPreset::Custom => {}
        }
    }

    /// Delegation narrowing: a child may tighten, never widen, the
    /// parent's AI policy. MCP/A2A peer lists are machine-level (like
    /// ONNX/retrieval) and inherit from the parent wholesale.
    pub fn narrowed_by(&self, parent: &AiConfig) -> AiConfig {
        let mut child = self.clone();
        if child.autonomy.mode.cap() > parent.autonomy.mode.cap() {
            child.autonomy.mode = parent.autonomy.mode;
            child.autonomy.preset = AutonomyPreset::Custom;
        }
        // Verification: union of required kinds, stricter floor.
        let v = &mut child.verification;
        let p = &parent.verification;
        v.regression_tests |= p.regression_tests;
        v.hidden_tests |= p.hidden_tests;
        v.property_tests |= p.property_tests;
        v.mutation_testing |= p.mutation_testing;
        v.static_analysis |= p.static_analysis;
        v.security_scan |= p.security_scan;
        v.independent_review |= p.independent_review;
        v.min_confidence = v.min_confidence.max(p.min_confidence);
        v.preset = VerificationPreset::Custom;
        // Budgets: tightest cap wins; 0 (uncapped) loses to any cap.
        let tighten = |child_cap: u64, parent_cap: u64| match (child_cap, parent_cap) {
            (0, p) => p,
            (c, 0) => c,
            (c, p) => c.min(p),
        };
        child.budget.max_tokens = tighten(child.budget.max_tokens, parent.budget.max_tokens);
        child.budget.max_cost_cents =
            tighten(child.budget.max_cost_cents, parent.budget.max_cost_cents);
        child.budget.max_wall_secs =
            tighten(child.budget.max_wall_secs, parent.budget.max_wall_secs);
        child.budget.preset = BudgetPreset::Custom;
        // Trajectory: monitor stays on if either side wants it, with
        // the stricter thresholds.
        child.trajectory.enabled |= parent.trajectory.enabled;
        child.trajectory.max_patch_oscillations = child
            .trajectory
            .max_patch_oscillations
            .min(parent.trajectory.max_patch_oscillations);
        child.trajectory.max_steps_since_milestone = child
            .trajectory
            .max_steps_since_milestone
            .min(parent.trajectory.max_steps_since_milestone);
        child.trajectory.max_repeated_observations = child
            .trajectory
            .max_repeated_observations
            .min(parent.trajectory.max_repeated_observations);
        child.trajectory.budget_ask_fraction = child
            .trajectory
            .budget_ask_fraction
            .min(parent.trajectory.budget_ask_fraction);
        child.context.budget_chars = child.context.budget_chars.min(parent.context.budget_chars);
        child.mcp.clone_from(&parent.mcp);
        child.a2a.clone_from(&parent.a2a);
        child.a2a.contract.allow_subdelegation &= parent.a2a.contract.allow_subdelegation;
        child
    }

    /// Compact one-line summary for panel headers / status strips.
    pub fn summary_line(&self) -> String {
        format!(
            "autonomy {} · verify {} (≥{:.0}%) · budget {} · context {} chars · MCP sampling {} · A2A {} peer(s)",
            self.autonomy.preset.label(),
            self.verification.preset.label(),
            self.verification.min_confidence * 100.0,
            self.budget.preset.label(),
            self.context.budget_chars,
            crate::core::mcp_hub::format_cents(self.mcp.sampling_budget_cents),
            self.a2a.enabled_peers().len(),
        )
    }

    /// The shared settings rows (presets first, raw knobs under them).
    pub fn rows(&self) -> Vec<AiSettingRow> {
        let row = |id, group, label: &str, value: String, hint| AiSettingRow {
            id,
            group,
            label: label.to_string(),
            value,
            hint,
        };
        let v = &self.verification;
        let b = &self.budget;
        let t = &self.trajectory;
        let c = &self.a2a.contract;
        vec![
            row(
                "autonomy_preset",
                "Autonomy",
                "Autonomy preset",
                self.autonomy.preset.label().into(),
                "cautious / balanced / autonomous: routing + monitor strictness",
            ),
            row(
                "autonomy_mode",
                "Autonomy",
                "Routing mode",
                self.autonomy.mode.label().into(),
                "least-autonomy-necessary router, capped or floored",
            ),
            row(
                "verification_preset",
                "Verification",
                "Verification preset",
                v.preset.label().into(),
                "light / standard / strict portfolio",
            ),
            row(
                "verify_regression",
                "Verification",
                "Regression tests",
                on_off(v.regression_tests),
                "execution-grounded, hard-fail",
            ),
            row(
                "verify_hidden",
                "Verification",
                "Hidden tests",
                on_off(v.hidden_tests),
                "held-out oracle, strongest weight",
            ),
            row(
                "verify_property",
                "Verification",
                "Property tests",
                on_off(v.property_tests),
                "invariants over generated cases",
            ),
            row(
                "verify_mutation",
                "Verification",
                "Mutation testing",
                on_off(v.mutation_testing),
                "kills mutants or the tests are weak",
            ),
            row(
                "verify_static",
                "Verification",
                "Static analysis",
                on_off(v.static_analysis),
                "lint / type / clippy gate",
            ),
            row(
                "verify_security",
                "Verification",
                "Security scan",
                on_off(v.security_scan),
                "hard-fail on findings",
            ),
            row(
                "verify_independent",
                "Verification",
                "Independent review",
                on_off(v.independent_review),
                "different model/human than author",
            ),
            row(
                "verify_self",
                "Verification",
                "Self-review",
                on_off(v.self_review),
                "weakest; never sufficient alone",
            ),
            row(
                "min_confidence",
                "Verification",
                "Confidence floor",
                format!("{:.0}%", v.min_confidence * 100.0),
                "PatchProof portfolio score required for review",
            ),
            row(
                "budget_preset",
                "Budget",
                "Budget preset",
                b.preset.label().into(),
                "frugal / balanced / deep / uncapped",
            ),
            row(
                "budget_tokens",
                "Budget",
                "Token budget",
                cap_label(b.max_tokens, "tokens"),
                "per task tree; 0 = uncapped",
            ),
            row(
                "budget_cost",
                "Budget",
                "Cost budget",
                if b.max_cost_cents == 0 {
                    "uncapped".into()
                } else {
                    crate::core::mcp_hub::format_cents(b.max_cost_cents)
                },
                "per task tree",
            ),
            row(
                "budget_wall",
                "Budget",
                "Wall-time budget",
                cap_label(b.max_wall_secs, "s"),
                "per task tree",
            ),
            row(
                "trajectory_enabled",
                "Trajectory",
                "Trajectory monitor",
                on_off(t.enabled),
                "online failure prediction from run shape",
            ),
            row(
                "traj_oscillations",
                "Trajectory",
                "Stop at patch oscillations",
                t.max_patch_oscillations.to_string(),
                "A->B->A patch cycles",
            ),
            row(
                "traj_steps",
                "Trajectory",
                "Relocalize after stale steps",
                t.max_steps_since_milestone.to_string(),
                "steps without a milestone",
            ),
            row(
                "traj_repeated",
                "Trajectory",
                "Compress at repeated observations",
                t.max_repeated_observations.to_string(),
                "same observation clusters",
            ),
            row(
                "context_chars",
                "Context",
                "Context pack budget",
                format!("{} chars", self.context.budget_chars),
                "compiled evidence cap per task",
            ),
            row(
                "mcp_sampling_budget",
                "MCP",
                "Sampling budget / server",
                crate::core::mcp_hub::format_cents(self.mcp.sampling_budget_cents),
                "$0 = servers may not sample completions",
            ),
            row(
                "mcp_sampling_approval",
                "MCP",
                "Sampling approval",
                on_off(self.mcp.sampling_require_approval),
                "ask before a server samples",
            ),
            row(
                "mcp_trace_capacity",
                "MCP",
                "Trace log capacity",
                self.mcp.trace_log_capacity.to_string(),
                "call records retained",
            ),
            row(
                "a2a_deadline",
                "A2A",
                "Contract deadline",
                cap_label(c.deadline_secs, "s"),
                "default for new contracts",
            ),
            row(
                "a2a_subdelegation",
                "A2A",
                "Subdelegation",
                on_off(c.allow_subdelegation),
                "contracted agents may delegate on",
            ),
            row(
                "a2a_approval",
                "A2A",
                "Contract approval",
                on_off(c.require_approval),
                "human approves before execution",
            ),
            row(
                "a2a_max_depth",
                "A2A",
                "Contract max depth",
                c.max_depth.to_string(),
                "deepest delegation chain",
            ),
            row(
                "a2a_budget_tokens",
                "A2A",
                "Contract token budget",
                cap_label(c.budget_tokens, "tokens"),
                "stamped on new contracts",
            ),
            row(
                "a2a_listener",
                "A2A",
                "Loopback listener",
                if self.a2a.listener_enabled {
                    format!("on (port {})", self.a2a.listener_port)
                } else {
                    "off".into()
                },
                "serve agent card + tasks on 127.0.0.1",
            ),
            row(
                "a2a_push",
                "A2A",
                "Push notifications",
                on_off(self.a2a.push_notifications),
                "deliver task updates to registered webhooks",
            ),
            row(
                "a2a_budget_cost",
                "A2A",
                "Contract cost budget",
                if c.budget_cost_cents == 0 {
                    "uncapped".into()
                } else {
                    crate::core::mcp_hub::format_cents(c.budget_cost_cents)
                },
                "stamped on new contracts",
            ),
        ]
    }

    /// Advance one setting to its next value (the panels' click/Enter
    /// action). Editing a raw knob flips its preset to `custom`.
    /// Returns false for an unknown id.
    pub fn cycle(&mut self, id: &str) -> bool {
        fn cycle_u64(value: &mut u64, steps: &[u64]) {
            // Steps may end in 0 (uncapped/off): exact match advances
            // (wrapping), otherwise jump to the next larger step.
            *value = match steps.iter().position(|s| s == value) {
                Some(i) => steps[(i + 1) % steps.len()],
                None => steps
                    .iter()
                    .copied()
                    .filter(|s| *s > *value)
                    .min()
                    .unwrap_or(steps[0]),
            };
        }
        match id {
            "autonomy_preset" => {
                let next = self.autonomy.preset.next();
                self.apply_autonomy_preset(next);
            }
            "autonomy_mode" => {
                self.autonomy.mode = self.autonomy.mode.next();
                self.autonomy.preset = AutonomyPreset::Custom;
            }
            "verification_preset" => {
                let next = self.verification.preset.next();
                self.verification.apply_preset(next);
            }
            "verify_regression" => self.verification.regression_tests ^= true,
            "verify_hidden" => self.verification.hidden_tests ^= true,
            "verify_property" => self.verification.property_tests ^= true,
            "verify_mutation" => self.verification.mutation_testing ^= true,
            "verify_static" => self.verification.static_analysis ^= true,
            "verify_security" => self.verification.security_scan ^= true,
            "verify_independent" => self.verification.independent_review ^= true,
            "verify_self" => self.verification.self_review ^= true,
            "min_confidence" => {
                let cur = self.verification.min_confidence;
                self.verification.min_confidence = [0.5f32, 0.7, 0.85, 0.95]
                    .into_iter()
                    .find(|s| *s > cur + f32::EPSILON)
                    .unwrap_or(0.5);
            }
            "budget_preset" => {
                let next = self.budget.preset.next();
                self.budget.apply_preset(next);
            }
            "budget_tokens" => {
                cycle_u64(
                    &mut self.budget.max_tokens,
                    &[200_000, 2_000_000, 20_000_000, 0],
                );
                self.budget.preset = BudgetPreset::Custom;
            }
            "budget_cost" => {
                cycle_u64(&mut self.budget.max_cost_cents, &[100, 1_000, 10_000, 0]);
                self.budget.preset = BudgetPreset::Custom;
            }
            "budget_wall" => {
                cycle_u64(&mut self.budget.max_wall_secs, &[600, 3_600, 14_400, 0]);
                self.budget.preset = BudgetPreset::Custom;
            }
            "trajectory_enabled" => self.trajectory.enabled ^= true,
            "traj_oscillations" => {
                self.trajectory.max_patch_oscillations =
                    match self.trajectory.max_patch_oscillations {
                        0..=2 => 3,
                        3 => 5,
                        _ => 2,
                    };
                self.autonomy.preset = AutonomyPreset::Custom;
            }
            "traj_steps" => {
                self.trajectory.max_steps_since_milestone =
                    match self.trajectory.max_steps_since_milestone {
                        0..=12 => 25,
                        25 => 50,
                        _ => 12,
                    };
                self.autonomy.preset = AutonomyPreset::Custom;
            }
            "traj_repeated" => {
                self.trajectory.max_repeated_observations =
                    match self.trajectory.max_repeated_observations {
                        0..=2 => 3,
                        3 => 5,
                        _ => 2,
                    };
                self.autonomy.preset = AutonomyPreset::Custom;
            }
            "context_chars" => {
                let cur = self.context.budget_chars;
                self.context.budget_chars = [6_000usize, 12_000, 24_000, 48_000, 96_000]
                    .into_iter()
                    .find(|s| *s > cur)
                    .unwrap_or(6_000);
            }
            "mcp_sampling_budget" => {
                cycle_u64(&mut self.mcp.sampling_budget_cents, &[100, 500, 2_500, 0]);
            }
            "mcp_sampling_approval" => self.mcp.sampling_require_approval ^= true,
            "mcp_trace_capacity" => {
                let cur = self.mcp.trace_log_capacity;
                self.mcp.trace_log_capacity = [50usize, 200, 1_000, 5_000]
                    .into_iter()
                    .find(|s| *s > cur)
                    .unwrap_or(50);
            }
            "a2a_deadline" => {
                cycle_u64(
                    &mut self.a2a.contract.deadline_secs,
                    &[900, 3_600, 14_400, 0],
                );
            }
            "a2a_subdelegation" => self.a2a.contract.allow_subdelegation ^= true,
            "a2a_approval" => self.a2a.contract.require_approval ^= true,
            "a2a_max_depth" => {
                self.a2a.contract.max_depth = match self.a2a.contract.max_depth {
                    1 => 2,
                    2 => 3,
                    3 => 4,
                    _ => 1,
                };
            }
            "a2a_budget_tokens" => {
                cycle_u64(
                    &mut self.a2a.contract.budget_tokens,
                    &[100_000, 500_000, 2_000_000, 0],
                );
            }
            "a2a_listener" => self.a2a.listener_enabled ^= true,
            "a2a_push" => self.a2a.push_notifications ^= true,
            "a2a_budget_cost" => {
                cycle_u64(
                    &mut self.a2a.contract.budget_cost_cents,
                    &[100, 250, 1_000, 0],
                );
            }
            _ => return false,
        }
        if id.starts_with("verify_") || id == "min_confidence" {
            self.verification.preset = VerificationPreset::Custom;
        }
        true
    }
}


#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn ai_config_defaults_and_old_settings_parse() {
        // Settings written before `agent.ai` existed load with the
        // balanced defaults.
        let prefs: Preferences =
            serde_json::from_str(r#"{"version":5,"agent":{"backend":"builtin"}}"#).unwrap();
        assert_eq!(prefs.agent.ai, AiConfig::default());
        assert_eq!(prefs.agent.ai.autonomy.preset, AutonomyPreset::Balanced);
        prefs.validate().unwrap();
        // Round-trip keeps explicit policy.
        let mut ai = AiConfig::default();
        ai.apply_autonomy_preset(AutonomyPreset::Cautious);
        ai.mcp.toggle_server("fs");
        ai.mcp.cycle_ceiling("fs");
        ai.a2a.peers.push(A2aPeerConfig {
            id: "peer1".into(),
            name: "Peer One".into(),
            endpoint: "https://example.invalid/a2a".into(),
            ..Default::default()
        });
        let text = serde_json::to_string(&ai).unwrap();
        let back: AiConfig = serde_json::from_str(&text).unwrap();
        assert_eq!(back, ai);
        back.validate().unwrap();
    }

    #[test]
    fn ai_rows_cycle_every_setting() {
        let mut ai = AiConfig::default();
        let rows = ai.rows();
        assert!(rows.len() >= 25);
        for row in &rows {
            assert!(ai.cycle(row.id), "row {} must cycle", row.id);
        }
        assert!(!ai.cycle("no_such_setting"));
        ai.validate().unwrap();
        // Raw-knob edits flip presets to custom.
        let mut ai = AiConfig::default();
        ai.cycle("verify_hidden");
        assert_eq!(ai.verification.preset, VerificationPreset::Custom);
        assert!(ai.verification.hidden_tests);
        ai.cycle("budget_tokens");
        assert_eq!(ai.budget.preset, BudgetPreset::Custom);
    }
}
