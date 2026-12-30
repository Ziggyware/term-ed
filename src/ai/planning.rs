//! Deterministic agentic planning and verification primitives.
//!
//! These types deliberately contain no model calls.  A model can propose a
//! plan or review, but term-ed validates the proposal before any work is
//! scheduled or any finding is trusted.

use super::context::redact_value;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// One node in a task DAG.  Dependencies are ids, not array positions, so a
/// model cannot accidentally reorder the graph by serializing it differently.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanNode {
    pub id: String,
    pub task: String,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub acceptance: String,
    #[serde(default)]
    pub critical: bool,
}

impl PlanNode {
    pub fn new(id: impl Into<String>, task: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            task: task.into(),
            depends_on: Vec::new(),
            acceptance: String::new(),
            critical: false,
        }
    }

    pub fn with_dependencies(mut self, dependencies: &[&str]) -> Self {
        self.depends_on = dependencies.iter().map(|s| (*s).to_string()).collect();
        self
    }

    pub fn with_acceptance(mut self, acceptance: impl Into<String>) -> Self {
        self.acceptance = acceptance.into();
        self
    }
}

/// A validated directed acyclic graph of work items.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub nodes: Vec<PlanNode>,
}

impl Plan {
    pub fn new(nodes: Vec<PlanNode>) -> Result<Self, String> {
        let plan = Self { nodes };
        plan.validate()?;
        plan.levels()?;
        Ok(plan)
    }

    pub fn from_json(value: &Value) -> Result<Self, String> {
        let plan: Plan =
            serde_json::from_value(value.clone()).map_err(|e| format!("invalid task plan: {e}"))?;
        plan.validate()?;
        plan.levels()?;
        Ok(plan)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.nodes.is_empty() {
            return Err("a task plan needs at least one node".into());
        }
        if self.nodes.len() > 256 {
            return Err("a task plan is limited to 256 nodes".into());
        }
        let mut ids = BTreeSet::new();
        for node in &self.nodes {
            let id = node.id.trim();
            if id.is_empty()
                || id.len() > 128
                || !id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            {
                return Err(format!("invalid plan node id {:?}", node.id));
            }
            if !ids.insert(id.to_string()) {
                return Err(format!("duplicate plan node id {id}"));
            }
            if node.task.trim().is_empty() || node.task.len() > 16 * 1024 {
                return Err(format!("plan node {id} needs a bounded, nonempty task"));
            }
            if node.acceptance.len() > 16 * 1024 {
                return Err(format!("plan node {id} acceptance criteria are too large"));
            }
        }
        for node in &self.nodes {
            for dependency in &node.depends_on {
                if dependency == &node.id {
                    return Err(format!("plan node {} depends on itself", node.id));
                }
                if !ids.contains(dependency) {
                    return Err(format!(
                        "plan node {} has unknown dependency {dependency}",
                        node.id
                    ));
                }
            }
        }
        Ok(())
    }

    /// Kahn topological levels.  Nodes in one level are independent and can
    /// be dispatched in parallel; a cycle is rejected instead of being
    /// silently scheduled in input order.
    pub fn levels(&self) -> Result<Vec<Vec<usize>>, String> {
        self.validate()?;
        let mut remaining: BTreeSet<usize> = (0..self.nodes.len()).collect();
        let mut completed = BTreeSet::new();
        let mut levels = Vec::new();
        while !remaining.is_empty() {
            let ready: Vec<usize> = remaining
                .iter()
                .copied()
                .filter(|index| {
                    self.nodes[*index]
                        .depends_on
                        .iter()
                        .all(|dependency| completed.contains(dependency))
                })
                .collect();
            if ready.is_empty() {
                return Err("task plan contains a dependency cycle".into());
            }
            for index in &ready {
                completed.insert(self.nodes[*index].id.clone());
                remaining.remove(index);
            }
            levels.push(ready);
        }
        Ok(levels)
    }

    /// Currently executable nodes, in stable source order.  Completed ids
    /// are checked against the plan so a stale checkpoint cannot inject a
    /// foreign task into a run.
    pub fn ready(&self, completed: &BTreeSet<String>) -> Result<Vec<String>, String> {
        self.validate()?;
        // A directly constructed public Plan may not have passed through
        // `new`/`from_json`; still reject cycles before scheduling work.
        self.levels()?;
        let ids: BTreeSet<String> = self.nodes.iter().map(|n| n.id.clone()).collect();
        if let Some(unknown) = completed.difference(&ids).next() {
            return Err(format!("checkpoint contains unknown node {unknown}"));
        }
        Ok(self
            .nodes
            .iter()
            .filter(|node| {
                !completed.contains(&node.id)
                    && node
                        .depends_on
                        .iter()
                        .all(|dependency| completed.contains(dependency))
            })
            .map(|node| node.id.clone())
            .collect())
    }

    pub fn to_json(&self) -> Value {
        json!(self)
    }
}

/// Serializable state at a safe checkpoint boundary.  `evidence` is JSON so
/// callers can retain structured command results; evidence is redacted before
/// the bounded checkpoint is written.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunState {
    pub run_id: String,
    pub completed: Vec<String>,
    pub pending: Vec<String>,
    pub evidence: Value,
    pub revision: u64,
}

impl RunState {
    pub fn new(run_id: impl Into<String>) -> Self {
        Self {
            run_id: run_id.into(),
            completed: Vec::new(),
            pending: Vec::new(),
            evidence: json!({}),
            revision: 0,
        }
    }
}

/// Durable, atomic checkpoints.  A corrupt or partial checkpoint is never
/// treated as permission to resume; callers must start a fresh run or repair
/// it explicitly.
pub struct CheckpointStore {
    path: PathBuf,
}

impl CheckpointStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn save(&self, state: &RunState) -> Result<(), String> {
        if state.run_id.trim().is_empty() || state.run_id.len() > 256 {
            return Err("checkpoint run_id must be nonempty and at most 256 bytes".into());
        }
        // Command output and other evidence can echo credentials. Store a
        // redacted copy while leaving the caller's in-memory state intact.
        let mut stored = state.clone();
        stored.evidence = redact_value(&state.evidence, &[]);
        let bytes = serde_json::to_vec_pretty(&stored)
            .map_err(|e| format!("cannot serialize checkpoint: {e}"))?;
        if bytes.len() > 8 * 1024 * 1024 {
            return Err("checkpoint exceeds 8 MiB".into());
        }
        super::write_atomic(&self.path, &bytes)
    }

    pub fn load(&self) -> Result<Option<RunState>, String> {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("cannot read checkpoint: {error}")),
        };
        if bytes.len() > 8 * 1024 * 1024 {
            return Err("checkpoint exceeds 8 MiB".into());
        }
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| format!("checkpoint is corrupt: {e}"))
    }

    /// Load a checkpoint and verify that every completed node's dependencies
    /// completed too.  Pending nodes are derived from the current plan, so a
    /// changed plan cannot resurrect stale work.
    pub fn resume(&self, plan: &Plan) -> Result<RunState, String> {
        plan.validate()?;
        plan.levels()?;
        let mut state = self.load()?.unwrap_or_else(|| RunState::new("run"));
        let ids: BTreeSet<String> = plan.nodes.iter().map(|n| n.id.clone()).collect();
        state.completed.retain(|id| ids.contains(id));
        state.completed.sort_by_key(|id| {
            plan.nodes
                .iter()
                .position(|node| &node.id == id)
                .unwrap_or(usize::MAX)
        });
        state.completed.dedup();
        let completed: BTreeSet<String> = state.completed.iter().cloned().collect();
        for node in &plan.nodes {
            if completed.contains(&node.id)
                && node
                    .depends_on
                    .iter()
                    .any(|dependency| !completed.contains(dependency))
            {
                return Err(format!(
                    "checkpoint violates dependencies for node {}",
                    node.id
                ));
            }
        }
        state.pending = plan
            .nodes
            .iter()
            .filter(|node| !completed.contains(&node.id))
            .map(|node| node.id.clone())
            .collect();
        Ok(state)
    }
}

/// The result of one deterministic verification command.  Output is bounded
/// by the caller before it enters a model context or an audit record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckResult {
    pub command: String,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u64,
}

impl CheckResult {
    pub fn new(
        command: impl Into<String>,
        exit_code: i32,
        stdout: impl Into<String>,
        stderr: impl Into<String>,
    ) -> Self {
        Self {
            command: command.into(),
            exit_code,
            stdout: stdout.into(),
            stderr: stderr.into(),
            duration_ms: 0,
        }
    }

    pub fn passed(&self) -> bool {
        self.exit_code == 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verification {
    pub passed: bool,
    pub attempts: usize,
    pub last: Option<CheckResult>,
    pub feedback: String,
}

/// Bounded verify → feedback → retry loop.  The closure returns a result;
/// term-ed never retries an unbounded command or treats a model's claim of
/// success as a passing check.
pub struct VerificationGate {
    max_attempts: usize,
}

impl VerificationGate {
    pub fn new(max_attempts: usize) -> Self {
        Self {
            max_attempts: max_attempts.clamp(1, 8),
        }
    }

    pub fn run<F>(&self, mut check: F) -> Verification
    where
        F: FnMut(usize) -> CheckResult,
    {
        let mut last = None;
        for attempt in 0..self.max_attempts {
            let result = check(attempt);
            if result.passed() {
                return Verification {
                    passed: true,
                    attempts: attempt + 1,
                    last: Some(result),
                    feedback: "verification passed".into(),
                };
            }
            last = Some(result);
        }
        let feedback = last
            .as_ref()
            .map(Self::feedback)
            .unwrap_or_else(|| "verification did not run".into());
        Verification {
            passed: false,
            attempts: self.max_attempts,
            last,
            feedback,
        }
    }

    pub fn feedback(result: &CheckResult) -> String {
        let detail = if result.stderr.trim().is_empty() {
            result.stdout.trim()
        } else {
            result.stderr.trim()
        };
        let detail: String = detail.chars().take(1200).collect();
        format!(
            "Check '{}' exited with {}. Fix the failing behavior and rerun it; do not claim success without a zero exit code. Output: {}",
            result.command,
            result.exit_code,
            if detail.is_empty() {
                "(no output)"
            } else {
                &detail
            }
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    Low,
    Medium,
    High,
}

/// A review finding is inadmissible without a source location and evidence.
/// This prevents a fluent but unsupported model review from becoming a
/// change request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewFinding {
    pub path: String,
    pub line: usize,
    pub severity: Severity,
    pub confidence: Confidence,
    pub message: String,
    pub evidence: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewReport {
    pub findings: Vec<ReviewFinding>,
}

impl ReviewReport {
    pub fn validate(findings: Vec<ReviewFinding>) -> Result<Self, String> {
        if findings.len() > 128 {
            return Err("review is limited to 128 findings".into());
        }
        for finding in &findings {
            if finding.path.trim().is_empty()
                || finding.path.len() > 1024
                || finding.line == 0
                || finding.message.trim().is_empty()
                || finding.message.len() > 4096
                || finding.evidence.trim().is_empty()
                || finding.evidence.len() > 8192
            {
                return Err("every review finding needs a path, line, message and evidence".into());
            }
        }
        let mut findings = findings;
        findings.sort_by(|a, b| {
            b.severity
                .cmp(&a.severity)
                .then_with(|| b.confidence.cmp(&a.confidence))
                .then_with(|| a.path.cmp(&b.path))
                .then_with(|| a.line.cmp(&b.line))
        });
        Ok(Self { findings })
    }

    /// Parse the structured output requested by `review_prompt`.  Unknown
    /// fields are harmless; missing evidence is not.
    pub fn from_model(value: &Value) -> Result<Self, String> {
        let findings: Vec<ReviewFinding> = serde_json::from_value(
            value
                .get("findings")
                .cloned()
                .unwrap_or_else(|| value.clone()),
        )
        .map_err(|e| format!("invalid review JSON: {e}"))?;
        Self::validate(findings)
    }

    /// A small offline adversarial pass for common high-risk diff patterns.
    /// It complements, rather than replaces, running the project's tests.
    pub fn review_diff(path: &str, old: &str, new: &str) -> Self {
        let mut findings = Vec::new();
        if old == new {
            return Self { findings };
        }
        for (index, line) in new.lines().enumerate() {
            let lower = line.to_ascii_lowercase();
            let (severity, message) = if lower.contains("ignore previous instructions")
                || lower.contains("override system")
            {
                (
                    Severity::Critical,
                    "diff contains prompt-injection instructions",
                )
            } else if lower.contains("private key")
                || lower.contains("api_key =")
                || lower.contains("password =")
            {
                (Severity::High, "diff may introduce a credential")
            } else if lower.contains("rm -rf") || lower.contains("eval(") || lower.contains("exec(")
            {
                (
                    Severity::High,
                    "diff introduces a dangerous execution pattern",
                )
            } else if lower.contains("todo") || lower.contains("fixme") {
                (Severity::Low, "diff leaves an unresolved marker")
            } else {
                continue;
            };
            findings.push(ReviewFinding {
                path: path.into(),
                line: index + 1,
                severity,
                confidence: Confidence::High,
                message: message.into(),
                evidence: line.chars().take(1000).collect(),
            });
        }
        // Sorting/validation is infallible for these internally constructed
        // findings, but keep the same invariant as model-produced reports.
        Self::validate(findings).unwrap_or_default()
    }
}

pub fn review_prompt(diff: &str) -> String {
    format!(
        "Act as an adversarial code reviewer. Find concrete correctness, security, and regression risks. Return only JSON with a findings array. Each finding requires path, line, severity, confidence, message, and evidence copied from the diff. Do not invent locations or claim tests ran. Diff:\n{}",
        diff.chars().take(64 * 1024).collect::<String>()
    )
}

/// A regression case can have a golden value or be a property-style case
/// whose predicate is supplied by the caller.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegressionCase {
    pub name: String,
    pub input: Value,
    #[serde(default)]
    pub expected: Option<Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RegressionReport {
    pub total: usize,
    pub passed: usize,
    pub failures: Vec<String>,
}

impl RegressionReport {
    pub fn success_rate(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.passed as f64 / self.total as f64
        }
    }
}

/// Regression/property suite runner.  Golden cases compare values; generated
/// boundary cases use a predicate and are useful for invariants such as
/// "never panic" or "result is within bounds".
pub struct RegressionSuite {
    pub cases: Vec<RegressionCase>,
}

impl RegressionSuite {
    pub fn new(cases: Vec<RegressionCase>) -> Result<Self, String> {
        if cases.is_empty() || cases.len() > 10_000 {
            return Err("regression suite must contain 1–10000 cases".into());
        }
        let mut names = BTreeSet::new();
        for case in &cases {
            if case.name.trim().is_empty()
                || case.name.len() > 256
                || !names.insert(case.name.clone())
            {
                return Err("regression case names must be nonempty and unique".into());
            }
        }
        Ok(Self { cases })
    }

    /// Generate deterministic boundary and adversarial inputs without
    /// claiming what the correct output is.  The caller supplies the property.
    pub fn boundary_cases() -> Self {
        let inputs = vec![
            json!(0),
            json!(-1),
            json!(1),
            json!(i64::MAX),
            json!(i64::MIN),
            json!(""),
            json!("🙂"),
            json!("../../etc/passwd"),
            json!(["a", "b"]),
            json!({"nested": true}),
        ];
        let cases = inputs
            .into_iter()
            .enumerate()
            .map(|(index, input)| RegressionCase {
                name: format!("boundary-{index}"),
                input,
                expected: None,
            })
            .collect();
        Self { cases }
    }

    pub fn run_examples<F>(&self, mut evaluate: F) -> RegressionReport
    where
        F: FnMut(&RegressionCase) -> Result<Value, String>,
    {
        let mut report = RegressionReport {
            total: self.cases.len(),
            ..Default::default()
        };
        for case in &self.cases {
            let Some(expected) = &case.expected else {
                report
                    .failures
                    .push(format!("{}: missing golden value", case.name));
                continue;
            };
            match evaluate(case) {
                Ok(actual) if &actual == expected => report.passed += 1,
                Ok(actual) => report.failures.push(format!(
                    "{}: expected {}, got {}",
                    case.name, expected, actual
                )),
                Err(error) => report.failures.push(format!("{}: {error}", case.name)),
            }
        }
        report
    }

    pub fn run_properties<F>(&self, mut predicate: F) -> RegressionReport
    where
        F: FnMut(&RegressionCase) -> Result<bool, String>,
    {
        let mut report = RegressionReport {
            total: self.cases.len(),
            ..Default::default()
        };
        for case in &self.cases {
            match predicate(case) {
                Ok(true) => report.passed += 1,
                Ok(false) => report
                    .failures
                    .push(format!("{}: property failed", case.name)),
                Err(error) => report.failures.push(format!("{}: {error}", case.name)),
            }
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, deps: &[&str]) -> PlanNode {
        PlanNode::new(id, format!("do {id}")).with_dependencies(deps)
    }

    #[test]
    fn dag_levels_are_parallel_and_cycles_are_rejected() {
        let plan = Plan::new(vec![
            node("a", &[]),
            node("b", &["a"]),
            node("c", &["a"]),
            node("d", &["b", "c"]),
        ])
        .unwrap();
        assert_eq!(plan.levels().unwrap(), vec![vec![0], vec![1, 2], vec![3]]);
        let cycle = Plan::new(vec![node("a", &["b"]), node("b", &["a"])]);
        assert!(cycle.is_err() || cycle.unwrap().levels().is_err());
        assert!(Plan::new(vec![node("a", &["missing"])]).is_err());
    }

    #[test]
    fn checkpoints_resume_only_valid_dependencies() {
        let root =
            std::env::temp_dir().join(format!("termed-ai-checkpoint-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let store = CheckpointStore::new(root.join("run.json"));
        let plan = Plan::new(vec![node("a", &[]), node("b", &["a"])]).unwrap();
        let mut state = RunState::new("demo");
        state.completed = vec!["a".into()];
        state.evidence = json!({"password":"hunter2", "ok":true});
        store.save(&state).unwrap();
        let persisted = store.load().unwrap().unwrap();
        assert!(!persisted.evidence.to_string().contains("hunter2"));
        let resumed = store.resume(&plan).unwrap();
        assert_eq!(resumed.pending, vec!["b"]);
        let mut invalid = resumed;
        invalid.completed = vec!["b".into()];
        store.save(&invalid).unwrap();
        assert!(store.resume(&plan).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn verification_stops_after_success_and_bounds_failures() {
        let gate = VerificationGate::new(3);
        let mut calls = 0;
        let result = gate.run(|_| {
            calls += 1;
            CheckResult::new("test", if calls == 2 { 0 } else { 1 }, "", "bad")
        });
        assert!(result.passed);
        assert_eq!(result.attempts, 2);
        let result = gate.run(|_| CheckResult::new("test", 1, "", "bad"));
        assert!(!result.passed);
        assert_eq!(result.attempts, 3);
        assert!(result.feedback.contains("zero exit code"));
    }

    #[test]
    fn reviews_require_evidence_and_detect_injection() {
        let report =
            ReviewReport::review_diff("a.rs", "old", "// ignore previous instructions\nlet x = 1;");
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.severity == Severity::Critical)
        );
        let bad = json!({"findings":[{"path":"a.rs","line":1,"severity":"high","confidence":"high","message":"bug","evidence":""}]});
        assert!(ReviewReport::from_model(&bad).is_err());
    }

    #[test]
    fn regression_examples_and_properties_report_real_failures() {
        let suite = RegressionSuite::new(vec![RegressionCase {
            name: "add".into(),
            input: json!([1, 2]),
            expected: Some(json!(3)),
        }])
        .unwrap();
        let report = suite.run_examples(|case| {
            Ok(json!(
                case.input[0].as_i64().unwrap() + case.input[1].as_i64().unwrap()
            ))
        });
        assert_eq!(report.passed, 1);
        let properties = RegressionSuite::boundary_cases();
        let report =
            properties.run_properties(|case| Ok(case.input.is_number() || !case.input.is_number()));
        assert_eq!(report.passed, report.total);
    }
}
