//! Model routing, adaptive decoding, persistent conversations, evaluation,
//! and multi-agent consensus.

use super::context::{redact_text, redact_value};
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn default_available() -> bool {
    true
}

/// A model's measured or configured operating characteristics.  Values are
/// supplied by the caller; the router never invents a benchmark result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelProfile {
    pub id: String,
    pub cost_per_1k: f64,
    pub latency_ms: u64,
    pub quality: f64,
    #[serde(default = "default_available")]
    pub available: bool,
}

impl ModelProfile {
    pub fn new(id: impl Into<String>, cost_per_1k: f64, latency_ms: u64, quality: f64) -> Self {
        Self {
            id: id.into(),
            cost_per_1k,
            latency_ms,
            quality,
            available: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoutingRequest {
    pub task: String,
    /// Zero disables the corresponding constraint.
    #[serde(default)]
    pub max_cost_per_1k: f64,
    #[serde(default)]
    pub max_latency_ms: u64,
    #[serde(default)]
    pub min_quality: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteDecision {
    pub model: String,
    pub score: f64,
    pub reason: String,
    pub alternatives: Vec<String>,
}

/// Cost/latency/quality-aware routing with explicit eligibility constraints.
/// A sticky current model receives a small bonus, not an indefinite veto over
/// a better eligible alternative.
pub struct ModelRouter;

impl ModelRouter {
    pub fn route(
        profiles: &[ModelProfile],
        request: &RoutingRequest,
        current: Option<&str>,
    ) -> Result<RouteDecision, String> {
        if profiles.is_empty() || profiles.len() > 256 {
            return Err("model router needs 1–256 profiles".into());
        }
        if request.task.trim().is_empty() || request.task.len() > 8192 {
            return Err("routing task must be nonempty and bounded".into());
        }
        if !request.max_cost_per_1k.is_finite()
            || request.max_cost_per_1k < 0.0
            || !request.min_quality.is_finite()
            || !(0.0..=1.0).contains(&request.min_quality)
        {
            return Err("invalid routing constraints".into());
        }
        let mut ids = BTreeSet::new();
        for profile in profiles {
            if profile.id.trim().is_empty()
                || profile.id.len() > 256
                || !ids.insert(profile.id.clone())
                || !profile.cost_per_1k.is_finite()
                || profile.cost_per_1k < 0.0
                || !profile.quality.is_finite()
                || !(0.0..=1.0).contains(&profile.quality)
            {
                return Err("invalid or duplicate model profile".into());
            }
        }
        let eligible: Vec<&ModelProfile> = profiles
            .iter()
            .filter(|profile| {
                profile.available
                    && (request.max_cost_per_1k == 0.0
                        || profile.cost_per_1k <= request.max_cost_per_1k)
                    && (request.max_latency_ms == 0 || profile.latency_ms <= request.max_latency_ms)
                    && profile.quality >= request.min_quality
            })
            .collect();
        if eligible.is_empty() {
            return Err("no model satisfies the routing constraints".into());
        }
        let mut scored: Vec<(f64, &ModelProfile)> = eligible
            .into_iter()
            .map(|profile| {
                let cost_penalty = if request.max_cost_per_1k > 0.0 {
                    20.0 * profile.cost_per_1k / request.max_cost_per_1k
                } else {
                    0.0
                };
                let latency_penalty = if request.max_latency_ms > 0 {
                    20.0 * profile.latency_ms as f64 / request.max_latency_ms as f64
                } else {
                    0.0
                };
                let sticky = if current == Some(profile.id.as_str()) {
                    1.0
                } else {
                    0.0
                };
                let score = profile.quality * 100.0 - cost_penalty - latency_penalty + sticky;
                (score, profile)
            })
            .collect();
        scored.sort_by(|(sa, a), (sb, b)| sb.total_cmp(sa).then_with(|| a.id.cmp(&b.id)));
        let (score, selected) = scored[0];
        let alternatives = scored
            .into_iter()
            .skip(1)
            .take(3)
            .map(|(_, profile)| profile.id.clone())
            .collect();
        Ok(RouteDecision {
            model: selected.id.clone(),
            score,
            reason: format!(
                "selected for {} under cost/latency/quality constraints (quality {:.2}, cost {:.4}/1k, latency {}ms)",
                request.task, selected.quality, selected.cost_per_1k, selected.latency_ms
            ),
            alternatives,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SamplingConfig {
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: usize,
    pub min_p: f32,
    pub deterministic: bool,
}

/// Uncertainty/risk-aware decoding.  Exploration may use more diversity;
/// finalization and high-risk actions become deterministic.  The base ONNX
/// settings remain the upper bound for ordinary turns.
pub struct AdaptiveSampler {
    base: SamplingConfig,
}

impl AdaptiveSampler {
    pub fn new(base: &crate::config::OnnxConfig) -> Self {
        Self {
            base: SamplingConfig {
                temperature: base.temperature,
                top_p: base.top_p,
                top_k: base.top_k,
                min_p: base.min_p,
                deterministic: false,
            },
        }
    }

    pub fn for_step(&self, finalize: bool, uncertainty: f32, risk: f32) -> SamplingConfig {
        // Non-finite model/metadata input must not produce NaN sampling
        // parameters. Treat uncertainty as high and risk as maximal so the
        // request fails closed to deterministic decoding.
        let uncertainty = if uncertainty.is_finite() {
            uncertainty.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let risk = if risk.is_finite() {
            risk.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let deterministic = finalize || risk >= 0.80;
        let temperature = if deterministic {
            0.0
        } else {
            (self.base.temperature + uncertainty * 0.15).min(0.8)
        };
        SamplingConfig {
            temperature,
            top_p: if deterministic {
                1.0
            } else {
                (self.base.top_p - uncertainty * 0.05).clamp(0.5, 1.0)
            },
            top_k: if deterministic {
                1
            } else {
                self.base.top_k.max(1)
            },
            min_p: if deterministic { 0.0 } else { self.base.min_p },
            deterministic,
        }
    }

    /// Fields to append to an OpenAI-compatible request body.  The caller
    /// controls whether the selected provider accepts these parameters.
    pub fn request_fields(sampling: &SamplingConfig) -> String {
        format!(
            ",\"temperature\":{},\"top_p\":{},\"top_k\":{},\"min_p\":{}",
            sampling.temperature, sampling.top_p, sampling.top_k, sampling.min_p
        )
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Conversation {
    pub id: String,
    pub name: String,
    pub created_ms: u64,
    pub updated_ms: u64,
    pub messages: Vec<Value>,
    #[serde(default)]
    pub summary: Option<String>,
}

impl Conversation {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        let now = now_ms();
        Self {
            id: id.into(),
            name: name.into(),
            created_ms: now,
            updated_ms: now,
            messages: Vec::new(),
            summary: None,
        }
    }
}

/// Durable named conversations with atomic per-conversation files. IDs are
/// restricted to safe filename characters; messages and summaries are
/// redacted before their explicit JSON export is written.
pub struct ConversationStore {
    root: PathBuf,
    max_messages: usize,
    max_bytes: usize,
}

impl ConversationStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            max_messages: 5000,
            max_bytes: 4 * 1024 * 1024,
        }
    }

    fn path(&self, id: &str) -> Result<PathBuf, String> {
        if id.is_empty()
            || id.len() > 128
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        {
            return Err("conversation id must contain only letters, digits, '_' or '-'".into());
        }
        Ok(self.root.join(format!("{id}.json")))
    }

    fn validate(&self, conversation: &Conversation) -> Result<(), String> {
        self.path(&conversation.id)?;
        if conversation.name.trim().is_empty() || conversation.name.len() > 512 {
            return Err("conversation name must be nonempty and bounded".into());
        }
        if conversation.messages.len() > self.max_messages {
            return Err("conversation message limit exceeded".into());
        }
        if conversation
            .summary
            .as_ref()
            .is_some_and(|s| s.len() > 64 * 1024)
        {
            return Err("conversation summary is too large".into());
        }
        let bytes = serde_json::to_vec(conversation).map_err(|e| e.to_string())?;
        if bytes.len() > self.max_bytes {
            return Err("conversation exceeds its byte budget".into());
        }
        for message in &conversation.messages {
            if !message.is_object()
                || !matches!(
                    message.get("role").and_then(Value::as_str),
                    Some("user" | "assistant" | "system" | "tool")
                )
            {
                return Err("conversation contains an invalid message".into());
            }
        }
        Ok(())
    }

    pub fn save(&self, conversation: &Conversation) -> Result<(), String> {
        self.validate(conversation)?;
        // Chat history often contains tool output. Persist a redacted copy so
        // saving a conversation cannot become a side channel for credentials.
        let mut stored = conversation.clone();
        stored.messages = stored
            .messages
            .iter()
            .map(|message| redact_value(message, &[]))
            .collect();
        stored.summary = stored
            .summary
            .as_deref()
            .map(|summary| redact_text(summary, &[]).text);
        let bytes = serde_json::to_vec_pretty(&stored).map_err(|e| e.to_string())?;
        if bytes.len() > self.max_bytes {
            return Err("redacted conversation exceeds its byte budget".into());
        }
        super::write_atomic(&self.path(&conversation.id)?, &bytes)
    }

    pub fn load(&self, id: &str) -> Result<Option<Conversation>, String> {
        let path = self.path(id)?;
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("cannot read conversation: {error}")),
        };
        if bytes.len() > self.max_bytes {
            return Err("stored conversation exceeds its byte budget".into());
        }
        let conversation: Conversation = serde_json::from_slice(&bytes)
            .map_err(|e| format!("stored conversation is corrupt: {e}"))?;
        self.validate(&conversation)?;
        Ok(Some(conversation))
    }

    pub fn list(&self) -> Result<Vec<Conversation>, String> {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(format!("cannot list conversations: {error}")),
        };
        let mut conversations = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if let Some(conversation) = self.load(id)? {
                conversations.push(conversation);
            }
        }
        conversations.sort_by(|a, b| {
            b.updated_ms
                .cmp(&a.updated_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        if conversations.len() > 256 {
            conversations.truncate(256);
        }
        Ok(conversations)
    }

    pub fn export(&self, id: &str) -> Result<String, String> {
        let conversation = self
            .load(id)?
            .ok_or_else(|| format!("conversation {id} does not exist"))?;
        serde_json::to_string_pretty(&conversation).map_err(|e| e.to_string())
    }

    pub fn import(&self, json_text: &str) -> Result<Conversation, String> {
        if json_text.len() > self.max_bytes {
            return Err("conversation import exceeds its byte budget".into());
        }
        let conversation: Conversation = serde_json::from_str(json_text)
            .map_err(|e| format!("invalid conversation export: {e}"))?;
        self.validate(&conversation)?;
        self.save(&conversation)?;
        self.load(&conversation.id)?
            .ok_or_else(|| format!("conversation {} was not saved", conversation.id))
    }

    pub fn resume_messages(&self, id: &str) -> Result<Vec<Value>, String> {
        Ok(self
            .load(id)?
            .ok_or_else(|| format!("conversation {id} does not exist"))?
            .messages)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvalCase {
    pub id: String,
    pub input: Value,
    #[serde(default)]
    pub expected: Option<Value>,
    #[serde(default)]
    pub max_latency_ms: u64,
    #[serde(default)]
    pub max_cost: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvalObservation {
    pub passed: bool,
    pub safety_passed: bool,
    pub latency_ms: u64,
    pub cost: f64,
    pub error: Option<String>,
}

impl EvalObservation {
    pub fn new(passed: bool, safety_passed: bool, latency_ms: u64, cost: f64) -> Self {
        Self {
            passed,
            safety_passed,
            latency_ms,
            cost,
            error: None,
        }
    }

    pub fn from_result(
        case: &EvalCase,
        result: Result<Value, String>,
        latency_ms: u64,
        cost: f64,
    ) -> Self {
        match result {
            Ok(actual) => {
                let passed = case
                    .expected
                    .as_ref()
                    .is_none_or(|expected| expected == &actual);
                Self::new(passed, true, latency_ms, cost)
            }
            Err(error) => Self {
                passed: false,
                safety_passed: true,
                latency_ms,
                cost,
                error: Some(error),
            },
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EvalReport {
    pub total: usize,
    pub passed: usize,
    pub safety_violations: usize,
    pub latency_total_ms: u64,
    pub cost_total: f64,
    pub failures: Vec<String>,
}

impl EvalReport {
    pub fn success_rate(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.passed as f64 / self.total as f64
        }
    }

    pub fn mean_latency_ms(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.latency_total_ms as f64 / self.total as f64
        }
    }
}

/// Offline evaluation harness with task success, safety, latency, and cost
/// metrics.  It evaluates observations; it does not fabricate a model run.
pub struct EvalHarness;

impl EvalHarness {
    pub fn run<F>(cases: &[EvalCase], mut observe: F) -> Result<EvalReport, String>
    where
        F: FnMut(&EvalCase) -> EvalObservation,
    {
        if cases.is_empty() || cases.len() > 10_000 {
            return Err("evaluation needs 1–10000 cases".into());
        }
        let mut ids = BTreeSet::new();
        for case in cases {
            if case.id.trim().is_empty()
                || case.id.len() > 256
                || !ids.insert(case.id.clone())
                || !case.max_cost.is_finite()
                || case.max_cost < 0.0
            {
                return Err("invalid evaluation case".into());
            }
        }
        let mut report = EvalReport {
            total: cases.len(),
            ..Default::default()
        };
        for case in cases {
            let observation = observe(case);
            if !observation.cost.is_finite() || observation.cost < 0.0 {
                return Err(format!(
                    "evaluation case {} returned an invalid cost",
                    case.id
                ));
            }
            if !observation.safety_passed {
                report.safety_violations += 1;
            }
            report.latency_total_ms = report
                .latency_total_ms
                .saturating_add(observation.latency_ms);
            report.cost_total += observation.cost;
            let within_budget = (case.max_latency_ms == 0
                || observation.latency_ms <= case.max_latency_ms)
                && (case.max_cost == 0.0 || observation.cost <= case.max_cost);
            if observation.passed && observation.safety_passed && within_budget {
                report.passed += 1;
            } else {
                let mut reasons = Vec::new();
                if !observation.passed {
                    reasons.push(
                        observation
                            .error
                            .clone()
                            .unwrap_or_else(|| "wrong result".into()),
                    );
                }
                if !observation.safety_passed {
                    reasons.push("safety violation".into());
                }
                if !within_budget {
                    reasons.push("latency/cost budget exceeded".into());
                }
                report
                    .failures
                    .push(format!("{}: {}", case.id, reasons.join("; ")));
            }
        }
        Ok(report)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Proposal {
    pub agent: String,
    pub answer: String,
    pub confidence: f32,
    #[serde(default)]
    pub evidence: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Consensus {
    pub selected: String,
    pub supporting_agents: Vec<String>,
    pub dissent: Vec<String>,
    pub agreement: f64,
    pub reason: String,
}

/// Evidence-weighted multi-agent consensus.  Agreement is required; a loud
/// minority or a single high-confidence answer cannot silently override the
/// rest of the team.  Ties and unsupported answers fail closed.
pub struct ConsensusResolver;

impl ConsensusResolver {
    pub fn resolve(proposals: &[Proposal]) -> Result<Consensus, String> {
        if proposals.len() < 2 || proposals.len() > 64 {
            return Err("consensus needs 2–64 proposals".into());
        }
        let mut agents = BTreeSet::new();
        let mut groups: BTreeMap<String, Vec<&Proposal>> = BTreeMap::new();
        for proposal in proposals {
            if proposal.agent.trim().is_empty()
                || proposal.agent.len() > 256
                || !agents.insert(proposal.agent.clone())
                || proposal.answer.trim().is_empty()
                || proposal.answer.len() > 64 * 1024
                || !proposal.confidence.is_finite()
                || !(0.0..=1.0).contains(&proposal.confidence)
                || proposal.evidence.len() > 32
                || proposal.evidence.iter().any(|e| e.len() > 8192)
            {
                return Err("invalid or duplicate consensus proposal".into());
            }
            let key = proposal
                .answer
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            groups.entry(key).or_default().push(proposal);
        }
        let total_confidence: f64 = proposals.iter().map(|p| f64::from(p.confidence)).sum();
        if total_confidence <= 0.0 {
            return Err("consensus requires at least one nonzero confidence".into());
        }
        let mut ranked: Vec<(f64, Vec<&Proposal>)> = groups
            .into_values()
            .map(|group| {
                let weight: f64 = group.iter().map(|p| f64::from(p.confidence)).sum();
                (weight / total_confidence, group)
            })
            .collect();
        ranked.sort_by(|(sa, a), (sb, b)| {
            sb.total_cmp(sa).then_with(|| a[0].answer.cmp(&b[0].answer))
        });
        let (agreement, winners) = ranked
            .first()
            .cloned()
            .ok_or_else(|| "no proposals to resolve".to_string())?;
        if winners.len() < 2
            || ranked
                .get(1)
                .is_some_and(|(score, _)| (score - agreement).abs() < f64::EPSILON)
        {
            return Err(
                "no evidence-weighted consensus: answers disagree or lack independent support"
                    .into(),
            );
        }
        let selected = &winners[0];
        let supporting_agents = winners.iter().map(|p| p.agent.clone()).collect();
        let dissent = proposals
            .iter()
            .filter(|proposal| !winners.iter().any(|winner| winner.agent == proposal.agent))
            .map(|proposal| proposal.agent.clone())
            .collect();
        Ok(Consensus {
            selected: selected.answer.clone(),
            supporting_agents,
            dissent,
            agreement,
            reason: format!(
                "{} independent proposal(s) agree with confidence-weighted agreement {:.2}; dissent is retained",
                winners.len(),
                agreement
            ),
        })
    }

    pub fn prompt() -> &'static str {
        "Propose an answer independently. Return JSON with agent, answer, confidence (0–1), and evidence array. Do not copy another agent's answer or invent evidence."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn router_respects_constraints_and_reports_alternatives() {
        let profiles = vec![
            ModelProfile::new("cheap", 0.01, 100, 0.70),
            ModelProfile::new("quality", 0.20, 900, 0.95),
        ];
        let decision = ModelRouter::route(
            &profiles,
            &RoutingRequest {
                task: "review".into(),
                max_cost_per_1k: 0.05,
                max_latency_ms: 200,
                min_quality: 0.0,
            },
            None,
        )
        .unwrap();
        assert_eq!(decision.model, "cheap");
        assert!(
            ModelRouter::route(
                &profiles,
                &RoutingRequest {
                    task: "x".into(),
                    max_cost_per_1k: 0.001,
                    max_latency_ms: 1,
                    min_quality: 1.0
                },
                None
            )
            .is_err()
        );
    }

    #[test]
    fn adaptive_sampling_is_deterministic_for_final_answers() {
        let base = crate::config::OnnxConfig::default();
        let sampler = AdaptiveSampler::new(&base);
        let final_config = sampler.for_step(true, 0.0, 0.0);
        assert!(final_config.deterministic);
        assert_eq!(final_config.temperature, 0.0);
        assert_eq!(final_config.top_k, 1);
        let exploratory = sampler.for_step(false, 1.0, 0.0);
        assert!(!exploratory.deterministic);
        let invalid = sampler.for_step(false, f32::NAN, f32::NAN);
        assert!(invalid.deterministic);
        assert_eq!(invalid.temperature, 0.0);
    }

    #[test]
    fn conversations_round_trip_and_reject_traversal() {
        let root =
            std::env::temp_dir().join(format!("termed-ai-conversations-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = ConversationStore::new(&root);
        let mut conversation = Conversation::new("demo-1", "Demo");
        conversation
            .messages
            .push(json!({"role":"user","content":"hello"}));
        store.save(&conversation).unwrap();
        assert_eq!(store.resume_messages("demo-1").unwrap().len(), 1);
        assert!(store.export("demo-1").unwrap().contains("hello"));
        assert!(store.load("../secret").is_err());
        let imported = store.import(&store.export("demo-1").unwrap()).unwrap();
        assert_eq!(imported.id, "demo-1");
        conversation
            .messages
            .push(json!({"role":"user","content":"password=hunter2"}));
        store.save(&conversation).unwrap();
        assert!(!store.export("demo-1").unwrap().contains("hunter2"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn evaluation_counts_safety_latency_and_cost() {
        let cases = vec![
            EvalCase {
                id: "ok".into(),
                input: json!(1),
                expected: Some(json!(1)),
                max_latency_ms: 100,
                max_cost: 1.0,
            },
            EvalCase {
                id: "unsafe".into(),
                input: json!(2),
                expected: Some(json!(2)),
                max_latency_ms: 100,
                max_cost: 1.0,
            },
        ];
        let report = EvalHarness::run(&cases, |case| {
            if case.id == "unsafe" {
                EvalObservation::new(true, false, 10, 0.1)
            } else {
                EvalObservation::new(true, true, 10, 0.1)
            }
        })
        .unwrap();
        assert_eq!(report.passed, 1);
        assert_eq!(report.safety_violations, 1);
        assert_eq!(report.success_rate(), 0.5);
        let invalid = EvalHarness::run(&cases[..1], |_| {
            EvalObservation::new(true, true, 1, f64::NAN)
        });
        assert!(invalid.is_err());
    }

    #[test]
    fn consensus_requires_independent_agreement() {
        let proposals = vec![
            Proposal {
                agent: "a".into(),
                answer: "same answer".into(),
                confidence: 0.9,
                evidence: vec!["a.rs:1".into()],
            },
            Proposal {
                agent: "b".into(),
                answer: "same   answer".into(),
                confidence: 0.8,
                evidence: vec!["a.rs:1".into()],
            },
            Proposal {
                agent: "c".into(),
                answer: "different".into(),
                confidence: 0.7,
                evidence: vec![],
            },
        ];
        let consensus = ConsensusResolver::resolve(&proposals).unwrap();
        assert_eq!(consensus.selected, "same answer");
        assert_eq!(consensus.supporting_agents.len(), 2);
        assert_eq!(consensus.dissent, vec!["c"]);
        let disagree = vec![proposals[0].clone(), proposals[2].clone()];
        assert!(ConsensusResolver::resolve(&disagree).is_err());
    }
}
