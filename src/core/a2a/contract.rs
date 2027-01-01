//! Delegation contracts, acceptance evidence, task health, and failure injection.
#[allow(unused_imports)]
use super::*;

// ---------------------------------------------------------------------
// Delegation contracts: enforced terms of a handoff
// ---------------------------------------------------------------------
/// One acceptance criterion: what must be true, and what evidence
/// proves it. Required criteria gate acceptance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptanceCriterion {
    pub id: String,
    pub description: String,
    pub evidence_kind: String,
    pub required: bool,
}
impl AcceptanceCriterion {
    pub fn new(
        id: impl Into<String>,
        description: impl Into<String>,
        evidence_kind: impl Into<String>,
    ) -> Self {
        AcceptanceCriterion {
            id: id.into(),
            description: description.into(),
            evidence_kind: evidence_kind.into(),
            required: true,
        }
    }
    pub fn optional(mut self) -> Self {
        self.required = false;
        self
    }
    pub(super) fn to_json(&self) -> Value {
        json!({
            "id": self.id, "description": self.description,
            "evidenceKind": self.evidence_kind, "required": self.required,
        })
    }
    pub(super) fn from_json(value: &Value) -> Option<AcceptanceCriterion> {
        let obj = value.as_object()?;
        Some(AcceptanceCriterion {
            id: str_field(obj, "id")?.to_string(),
            description: str_field(obj, "description")
                .unwrap_or_default()
                .to_string(),
            evidence_kind: str_field(obj, "evidenceKind")
                .unwrap_or_default()
                .to_string(),
            required: obj.get("required").and_then(Value::as_bool).unwrap_or(true),
        })
    }
}
/// Evidence offered against one criterion. Only `verified` evidence
/// satisfies acceptance; an agent's say-so does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    pub criterion_id: String,
    pub kind: String,
    pub summary: String,
    pub artifact_id: Option<String>,
    pub verified: bool,
}
impl Evidence {
    pub fn verified(
        criterion_id: impl Into<String>,
        kind: impl Into<String>,
        summary: impl Into<String>,
    ) -> Self {
        Evidence {
            criterion_id: criterion_id.into(),
            kind: kind.into(),
            summary: summary.into(),
            artifact_id: None,
            verified: true,
        }
    }
}
/// Outcome of checking evidence against acceptance criteria.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptanceReport {
    pub satisfied: Vec<String>,
    pub missing: Vec<String>,
}
impl AcceptanceReport {
    pub fn accepted(&self) -> bool {
        self.missing.is_empty()
    }
}
/// Enforced terms of one delegation. Budget cap `0` = uncapped,
/// matching `agent_roster`. The approval flag and the tightest
/// budgets/deadline survive subdelegation: a child contract can
/// only narrow its parent, never widen it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationContract {
    pub id: String,
    pub delegator: String,
    pub delegatee: String,
    pub parent_task_id: Option<String>,
    pub acceptance_criteria: Vec<AcceptanceCriterion>,
    pub max_tokens: u64,
    pub max_cost_cents: u64,
    pub max_tool_calls: u64,
    pub deadline_unix: Option<i64>,
    pub idempotency_key: String,
    pub depth: u32,
    pub max_subdelegation_depth: u32,
    pub approval_required: bool,
    pub approved: bool,
    pub allowed_tools: Vec<String>,
}
impl DelegationContract {
    pub fn new(
        id: impl Into<String>,
        delegator: impl Into<String>,
        delegatee: impl Into<String>,
        idempotency_key: impl Into<String>,
    ) -> Self {
        DelegationContract {
            id: id.into(),
            delegator: delegator.into(),
            delegatee: delegatee.into(),
            parent_task_id: None,
            acceptance_criteria: Vec::new(),
            max_tokens: 0,
            max_cost_cents: 0,
            max_tool_calls: 0,
            deadline_unix: None,
            idempotency_key: idempotency_key.into(),
            depth: 0,
            max_subdelegation_depth: 2,
            approval_required: false,
            approved: false,
            allowed_tools: Vec::new(),
        }
    }
    pub fn with_criteria(mut self, criteria: Vec<AcceptanceCriterion>) -> Self {
        self.acceptance_criteria = criteria;
        self
    }
    pub fn with_budgets(
        mut self,
        max_tokens: u64,
        max_cost_cents: u64,
        max_tool_calls: u64,
    ) -> Self {
        self.max_tokens = max_tokens;
        self.max_cost_cents = max_cost_cents;
        self.max_tool_calls = max_tool_calls;
        self
    }
    pub fn with_deadline(mut self, deadline_unix: i64) -> Self {
        self.deadline_unix = Some(deadline_unix);
        self
    }
    pub fn with_max_depth(mut self, max_depth: u32) -> Self {
        self.max_subdelegation_depth = max_depth;
        self
    }
    pub fn requiring_approval(mut self) -> Self {
        self.approval_required = true;
        self
    }
    pub fn approve(mut self) -> Self {
        self.approved = true;
        self
    }
    pub fn with_allowed_tools(mut self, tools: Vec<String>) -> Self {
        self.allowed_tools = tools;
        self
    }
    /// Pre-flight enforcement before any work is sent or accepted:
    /// identity, idempotency key, depth, approval, deadline.
    pub fn validate(&self, now_unix: i64) -> Result<(), A2aError> {
        if self.id.trim().is_empty() || self.delegator.trim().is_empty() {
            return Err(A2aError::ContractViolation(
                "contract id and delegator must not be empty".into(),
            ));
        }
        if self.idempotency_key.trim().is_empty() {
            return Err(A2aError::ContractViolation(
                "idempotency key is required so duplicate delivery dedupes".into(),
            ));
        }
        if self.depth > self.max_subdelegation_depth {
            return Err(A2aError::DepthExceeded {
                depth: self.depth,
                max_depth: self.max_subdelegation_depth,
            });
        }
        if self.approval_required && !self.approved {
            return Err(A2aError::ApprovalRequired {
                contract_id: self.id.clone(),
            });
        }
        self.check_deadline(now_unix)
    }
    pub fn check_deadline(&self, now_unix: i64) -> Result<(), A2aError> {
        match self.deadline_unix {
            Some(deadline) if now_unix > deadline => Err(A2aError::DeadlineExceeded {
                deadline_unix: deadline,
                now_unix,
            }),
            _ => Ok(()),
        }
    }
    /// Budget enforcement: first exceeded dimension is the error.
    pub fn check_usage(&self, usage: Usage) -> Result<(), A2aError> {
        for (dimension, used, cap) in [
            ("tokens", usage.tokens, self.max_tokens),
            ("cost_cents", usage.cost_cents, self.max_cost_cents),
            ("tool_calls", usage.tool_calls, self.max_tool_calls),
        ] {
            if cap > 0 && used > cap {
                return Err(A2aError::BudgetExhausted {
                    dimension,
                    used,
                    cap,
                });
            }
        }
        Ok(())
    }
    pub fn remaining(&self, usage: Usage) -> Usage {
        let left = |used: u64, cap: u64| {
            if cap == 0 {
                0
            } else {
                cap.saturating_sub(used)
            }
        };
        Usage {
            tokens: left(usage.tokens, self.max_tokens),
            cost_cents: left(usage.cost_cents, self.max_cost_cents),
            tool_calls: left(usage.tool_calls, self.max_tool_calls),
        }
    }
    /// Tool authorization: empty allow-list means unrestricted;
    /// otherwise exact (case-insensitive) membership.
    pub fn authorize_tool(&self, tool: &str) -> Result<(), A2aError> {
        if self.allowed_tools.is_empty()
            || self
                .allowed_tools
                .iter()
                .any(|t| t.eq_ignore_ascii_case(tool))
        {
            Ok(())
        } else {
            Err(A2aError::ContractViolation(format!(
                "tool {tool:?} is outside the contract allow-list [{}]",
                self.allowed_tools.join(", ")
            )))
        }
    }
    /// Derive a subdelegation contract. Depth increments and is
    /// checked against the limit; budgets shrink to what remains
    /// after `spent`; deadline takes the earlier of the two; the
    /// approval requirement is inherited (OR) and a fresh approval
    /// is needed if the child newly requires it; criteria and the
    /// tool allow-list are inherited unless the child narrows them.
    pub fn child_contract(
        &self,
        id: impl Into<String>,
        delegatee: impl Into<String>,
        idempotency_key: impl Into<String>,
        spent: Usage,
    ) -> Result<DelegationContract, A2aError> {
        let depth = self.depth + 1;
        if depth > self.max_subdelegation_depth {
            return Err(A2aError::DepthExceeded {
                depth,
                max_depth: self.max_subdelegation_depth,
            });
        }
        // A capped dimension with nothing left cannot be expressed
        // as a child cap (`0` means uncapped), so refuse outright.
        self.check_usage(spent)?;
        let remaining = self.remaining(spent);
        for (dimension, parent_cap, left) in [
            ("tokens", self.max_tokens, remaining.tokens),
            ("cost_cents", self.max_cost_cents, remaining.cost_cents),
            ("tool_calls", self.max_tool_calls, remaining.tool_calls),
        ] {
            if parent_cap > 0 && left == 0 {
                return Err(A2aError::BudgetExhausted {
                    dimension,
                    used: parent_cap,
                    cap: parent_cap,
                });
            }
        }
        let cap = |parent_cap: u64, left: u64| if parent_cap == 0 { 0 } else { left };
        Ok(DelegationContract {
            id: id.into(),
            delegator: self.delegatee.clone(),
            delegatee: delegatee.into(),
            parent_task_id: self.parent_task_id.clone(),
            acceptance_criteria: self.acceptance_criteria.clone(),
            max_tokens: cap(self.max_tokens, remaining.tokens),
            max_cost_cents: cap(self.max_cost_cents, remaining.cost_cents),
            max_tool_calls: cap(self.max_tool_calls, remaining.tool_calls),
            deadline_unix: self.deadline_unix,
            idempotency_key: idempotency_key.into(),
            depth,
            max_subdelegation_depth: self.max_subdelegation_depth,
            approval_required: self.approval_required,
            // Approval of the parent covers the chain it authorized;
            // it never *removes* a requirement (see narrow()).
            approved: self.approved,
            allowed_tools: self.allowed_tools.clone(),
        })
    }
    /// Narrow this contract with requested child terms (used when a
    /// peer proposes its own subdelegation): every dimension takes
    /// the tighter value, approval requirement ORs, and widening
    /// attempts are silently clamped rather than honored.
    pub fn narrow(&self, requested: &DelegationContract) -> DelegationContract {
        let tighter_cap = |parent: u64, child: u64| match (parent, child) {
            (0, child) => child,
            (parent, 0) => parent,
            (parent, child) => parent.min(child),
        };
        let deadline = match (self.deadline_unix, requested.deadline_unix) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let allowed_tools = if self.allowed_tools.is_empty() {
            requested.allowed_tools.clone()
        } else if requested.allowed_tools.is_empty() {
            self.allowed_tools.clone()
        } else {
            self.allowed_tools
                .iter()
                .filter(|tool| {
                    requested
                        .allowed_tools
                        .iter()
                        .any(|r| r.eq_ignore_ascii_case(tool))
                })
                .cloned()
                .collect()
        };
        DelegationContract {
            id: requested.id.clone(),
            delegator: requested.delegator.clone(),
            delegatee: requested.delegatee.clone(),
            parent_task_id: requested.parent_task_id.clone(),
            acceptance_criteria: if requested.acceptance_criteria.is_empty() {
                self.acceptance_criteria.clone()
            } else {
                requested.acceptance_criteria.clone()
            },
            max_tokens: tighter_cap(self.max_tokens, requested.max_tokens),
            max_cost_cents: tighter_cap(self.max_cost_cents, requested.max_cost_cents),
            max_tool_calls: tighter_cap(self.max_tool_calls, requested.max_tool_calls),
            deadline_unix: deadline,
            idempotency_key: requested.idempotency_key.clone(),
            depth: requested.depth.max(self.depth),
            max_subdelegation_depth: self
                .max_subdelegation_depth
                .min(requested.max_subdelegation_depth),
            approval_required: self.approval_required || requested.approval_required,
            approved: self.approved && requested.approved,
            allowed_tools,
        }
    }
    /// Evidence-before-accept: every required criterion needs
    /// verified evidence of the declared kind (kind match is
    /// skipped when the criterion declares none).
    pub fn evaluate_evidence(&self, evidence: &[Evidence]) -> AcceptanceReport {
        let mut report = AcceptanceReport {
            satisfied: Vec::new(),
            missing: Vec::new(),
        };
        for criterion in &self.acceptance_criteria {
            let satisfied = evidence.iter().any(|item| {
                item.verified
                    && item.criterion_id == criterion.id
                    && (criterion.evidence_kind.is_empty()
                        || item.kind.eq_ignore_ascii_case(&criterion.evidence_kind))
            });
            if satisfied {
                report.satisfied.push(criterion.id.clone());
            } else if criterion.required {
                report.missing.push(criterion.id.clone());
            }
        }
        report
    }
    /// Accept a finished task only when it completed, stayed inside
    /// budget/deadline, and carries verified evidence for every
    /// required criterion. This is the delegator-side gate; a
    /// `completed` state alone never implies acceptance.
    pub fn accept(
        &self,
        task: &A2aTask,
        evidence: &[Evidence],
        now_unix: i64,
    ) -> Result<AcceptanceReport, A2aError> {
        if task.state != TaskState::Completed {
            return Err(A2aError::ContractViolation(format!(
                "task {} is {}, not completed",
                task.id,
                task.state.wire()
            )));
        }
        self.check_usage(task.usage)?;
        self.check_deadline(now_unix)?;
        let report = self.evaluate_evidence(evidence);
        if report.accepted() {
            Ok(report)
        } else {
            Err(A2aError::EvidenceMissing {
                criteria: report.missing.clone(),
            })
        }
    }
    pub fn to_metadata(&self) -> Value {
        json!({
            "contractId": self.id,
            "delegator": self.delegator,
            "delegatee": self.delegatee,
            "parentTaskId": self.parent_task_id,
            "acceptanceCriteria": self.acceptance_criteria.iter().map(AcceptanceCriterion::to_json).collect::<Vec<_>>(),
            "maxTokens": self.max_tokens,
            "maxCostCents": self.max_cost_cents,
            "maxToolCalls": self.max_tool_calls,
            "deadlineUnix": self.deadline_unix,
            "idempotencyKey": self.idempotency_key,
            "depth": self.depth,
            "maxSubdelegationDepth": self.max_subdelegation_depth,
            "approvalRequired": self.approval_required,
            "approved": self.approved,
            "allowedTools": self.allowed_tools,
            "protocolVersion": PROTOCOL_VERSION,
        })
    }
    pub fn from_metadata(value: &Value) -> Result<DelegationContract, A2aError> {
        let obj = value
            .as_object()
            .ok_or_else(|| A2aError::Protocol("delegation metadata is not an object".into()))?;
        if let Some(found) = str_field(obj, "protocolVersion") {
            let major = |v: &str| {
                v.trim()
                    .trim_start_matches('v')
                    .split('.')
                    .next()
                    .unwrap_or("")
                    .to_string()
            };
            if !found.trim().is_empty() && major(found) != major(PROTOCOL_VERSION) {
                return Err(A2aError::SchemaVersionMismatch {
                    expected: PROTOCOL_VERSION.to_string(),
                    found: found.to_string(),
                });
            }
        }
        let get_u64 = |key: &str| obj.get(key).and_then(Value::as_u64).unwrap_or(0);
        Ok(DelegationContract {
            id: str_field(obj, "contractId").unwrap_or_default().to_string(),
            delegator: str_field(obj, "delegator").unwrap_or_default().to_string(),
            delegatee: str_field(obj, "delegatee").unwrap_or_default().to_string(),
            parent_task_id: str_field(obj, "parentTaskId").map(str::to_string),
            acceptance_criteria: obj
                .get("acceptanceCriteria")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(AcceptanceCriterion::from_json)
                        .collect()
                })
                .unwrap_or_default(),
            max_tokens: get_u64("maxTokens"),
            max_cost_cents: get_u64("maxCostCents"),
            max_tool_calls: get_u64("maxToolCalls"),
            deadline_unix: obj.get("deadlineUnix").and_then(Value::as_i64),
            idempotency_key: str_field(obj, "idempotencyKey")
                .unwrap_or_default()
                .to_string(),
            depth: get_u64("depth") as u32,
            max_subdelegation_depth: obj
                .get("maxSubdelegationDepth")
                .and_then(Value::as_u64)
                .unwrap_or(2) as u32,
            approval_required: bool_field(obj, "approvalRequired"),
            approved: bool_field(obj, "approved"),
            allowed_tools: str_vec(obj, "allowedTools"),
        })
    }
    /// Attach these terms to an outbound message's metadata.
    pub fn attach_to(&self, message: &mut A2aMessage) {
        message
            .metadata
            .insert(DELEGATION_METADATA_KEY.into(), self.to_metadata());
    }
    /// Extract terms a peer attached, if any.
    pub fn extract_from(message: &A2aMessage) -> Result<Option<DelegationContract>, A2aError> {
        match message.metadata.get(DELEGATION_METADATA_KEY) {
            Some(value) => DelegationContract::from_metadata(value).map(Some),
            None => Ok(None),
        }
    }
    pub fn summary_line(&self) -> String {
        format!(
            "contract {} {} -> {} depth {}/{} tokens<={} cost<={}c tools<={} approval={} criteria={}",
            self.id,
            self.delegator,
            self.delegatee,
            self.depth,
            self.max_subdelegation_depth,
            self.max_tokens,
            self.max_cost_cents,
            self.max_tool_calls,
            if self.approval_required {
                if self.approved { "granted" } else { "REQUIRED" }
            } else {
                "not-required"
            },
            self.acceptance_criteria.len(),
        )
    }
}
/// Health verdict for a tracked task: crash/stall, deadline and
/// budget are terminal failure causes, not silent hangs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskHealth {
    Ok,
    Stalled { silent_secs: i64 },
    DeadlineExceeded,
    BudgetExhausted { dimension: &'static str },
    Terminal,
}
pub fn evaluate_task_health(
    task: &A2aTask,
    contract: Option<&DelegationContract>,
    now_unix: i64,
    stall_threshold_secs: i64,
) -> TaskHealth {
    if task.is_terminal() {
        return TaskHealth::Terminal;
    }
    if let Some(contract) = contract {
        if contract.check_deadline(now_unix).is_err() {
            return TaskHealth::DeadlineExceeded;
        }
        if let Err(A2aError::BudgetExhausted { dimension, .. }) = contract.check_usage(task.usage) {
            return TaskHealth::BudgetExhausted { dimension };
        }
    }
    let silent = now_unix.saturating_sub(task.updated_unix);
    if stall_threshold_secs > 0 && silent > stall_threshold_secs {
        return TaskHealth::Stalled {
            silent_secs: silent,
        };
    }
    TaskHealth::Ok
}

// ---------------------------------------------------------------------
// UE-392: delegation failure-injection verdicts
// ---------------------------------------------------------------------
/// A failure injected against a delegation contract in simulation.
/// Each verdict proves (or honestly fails to prove) one guarantee
/// before Michael trusts the contract with real work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DelegationFault {
    DuplicateDelivery,
    CrashMidTask,
    Cancellation,
    BudgetExhaustion,
    EvidenceGate,
}
impl DelegationFault {
    pub const ALL: [DelegationFault; 5] = [
        DelegationFault::DuplicateDelivery,
        DelegationFault::CrashMidTask,
        DelegationFault::Cancellation,
        DelegationFault::BudgetExhaustion,
        DelegationFault::EvidenceGate,
    ];
    pub fn title(self) -> &'static str {
        match self {
            DelegationFault::DuplicateDelivery => "duplicate delivery",
            DelegationFault::CrashMidTask => "crash mid-task",
            DelegationFault::Cancellation => "cancellation",
            DelegationFault::BudgetExhaustion => "budget exhaustion",
            DelegationFault::EvidenceGate => "evidence gate",
        }
    }
    pub fn guarantee(self) -> &'static str {
        match self {
            DelegationFault::DuplicateDelivery => "idempotency: re-delivery changes nothing twice",
            DelegationFault::CrashMidTask => {
                "rollback: a crashed task is never accepted; partial artifacts are discarded unaccepted"
            }
            DelegationFault::Cancellation => {
                "rollback: a canceled task cannot later complete or be accepted"
            }
            DelegationFault::BudgetExhaustion => {
                "budget: over-cap usage blocks acceptance even with verified evidence"
            }
            DelegationFault::EvidenceGate => {
                "evidence-before-accept: completed without verified evidence is not accepted"
            }
        }
    }
}
/// Outcome of one injected fault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaultVerdict {
    pub fault: DelegationFault,
    pub passed: bool,
    pub detail: String,
}
impl FaultVerdict {
    pub fn line(&self) -> String {
        format!(
            "[{}] {} — {} ({})",
            if self.passed { "PASS" } else { "FAIL" },
            self.fault.title(),
            self.fault.guarantee(),
            self.detail
        )
    }
}
/// All fault verdicts for one contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureInjectionReport {
    pub contract_id: String,
    pub verdicts: Vec<FaultVerdict>,
}
impl FailureInjectionReport {
    pub fn all_passed(&self) -> bool {
        !self.verdicts.is_empty() && self.verdicts.iter().all(|v| v.passed)
    }
    pub fn lines(&self) -> Vec<String> {
        let passed = self.verdicts.iter().filter(|v| v.passed).count();
        let mut lines = vec![format!(
            "failure injection for contract {}: {passed}/{} guarantees proven",
            self.contract_id,
            self.verdicts.len()
        )];
        lines.extend(self.verdicts.iter().map(FaultVerdict::line));
        lines
    }
}
/// Simulate the five delegation failures against `contract` using the
/// real state machine, stream reducer, health check, and acceptance
/// gate — no wire, no model. A verdict FAILs honestly when the
/// contract itself cannot prove the guarantee (empty idempotency
/// key, no budget cap, no required criterion), so the report doubles
/// as a contract-hardening checklist.
pub fn run_delegation_failure_injection(
    contract: &DelegationContract,
    now_unix: i64,
) -> FailureInjectionReport {
    let verified_evidence: Vec<Evidence> = contract
        .acceptance_criteria
        .iter()
        .map(|c| Evidence::verified(c.id.clone(), c.evidence_kind.clone(), "simulated"))
        .collect();
    let mut verdicts = Vec::new();

    // Duplicate delivery: same completion + artifact delivered twice
    // must fold to exactly one artifact and one terminal state.
    {
        let artifact = Artifact::text("sim-artifact", "result", "payload");
        let events = vec![
            StreamEvent::StatusUpdate {
                task_id: "sim-task".into(),
                state: TaskState::Working,
                message: None,
                final_: false,
            },
            StreamEvent::ArtifactUpdate {
                task_id: "sim-task".into(),
                artifact: artifact.clone(),
                append: false,
                last_chunk: true,
            },
            StreamEvent::StatusUpdate {
                task_id: "sim-task".into(),
                state: TaskState::Completed,
                message: None,
                final_: true,
            },
        ];
        let mut doubled = events.clone();
        doubled.extend(events.iter().cloned());
        let (task, report) = reduce_task_stream(
            A2aTask::new("sim-task", "sim-context", now_unix),
            &doubled,
            now_unix,
        );
        let key_ok = !contract.idempotency_key.trim().is_empty();
        let passed = key_ok
            && task.state == TaskState::Completed
            && task.artifacts.len() == 1
            && report.duplicates_ignored == events.len();
        verdicts.push(FaultVerdict {
            fault: DelegationFault::DuplicateDelivery,
            passed,
            detail: if key_ok {
                format!(
                    "idempotency key {:?}; {} duplicate events ignored, {} artifact(s) kept",
                    contract.idempotency_key,
                    report.duplicates_ignored,
                    task.artifacts.len()
                )
            } else {
                "contract has no idempotency key; duplicate submission cannot dedupe".into()
            },
        });
    }

    // Crash mid-task: working, then silence. Health must call it
    // stalled and the acceptance gate must refuse the partial work.
    {
        let mut task = A2aTask::new("sim-task", "sim-context", now_unix);
        let _ = task.transition(TaskState::Working, None, now_unix);
        task.upsert_artifact(Artifact::text("partial", "partial", "half-done"), false);
        let health = evaluate_task_health(&task, Some(contract), now_unix + 3_600, 300);
        let accepted = contract.accept(&task, &verified_evidence, now_unix).is_ok();
        let stalled = matches!(
            health,
            TaskHealth::Stalled { .. } | TaskHealth::DeadlineExceeded
        );
        verdicts.push(FaultVerdict {
            fault: DelegationFault::CrashMidTask,
            passed: stalled && !accepted,
            detail: format!(
                "health after 3600s silence: {health:?}; partial artifact accepted={accepted} (rollback = discard unaccepted)"
            ),
        });
    }

    // Cancellation: canceled is terminal; a late completion frame is
    // out-of-order and acceptance stays refused.
    {
        let events = vec![
            StreamEvent::StatusUpdate {
                task_id: "sim-task".into(),
                state: TaskState::Working,
                message: None,
                final_: false,
            },
            StreamEvent::StatusUpdate {
                task_id: "sim-task".into(),
                state: TaskState::Canceled,
                message: None,
                final_: true,
            },
            StreamEvent::StatusUpdate {
                task_id: "sim-task".into(),
                state: TaskState::Completed,
                message: None,
                final_: true,
            },
        ];
        let (task, report) = reduce_task_stream(
            A2aTask::new("sim-task", "sim-context", now_unix),
            &events,
            now_unix,
        );
        let accepted = contract.accept(&task, &verified_evidence, now_unix).is_ok();
        verdicts.push(FaultVerdict {
            fault: DelegationFault::Cancellation,
            passed: task.state == TaskState::Canceled
                && report.out_of_order_ignored == 1
                && !accepted,
            detail: format!(
                "final state {}; late completion ignored; accepted={accepted}",
                task.state.wire()
            ),
        });
    }

    // Budget exhaustion: completed + verified evidence + usage one
    // unit over the first capped dimension must still be refused.
    {
        let capped = [
            ("tokens", contract.max_tokens),
            ("cost_cents", contract.max_cost_cents),
            ("tool_calls", contract.max_tool_calls),
        ]
        .into_iter()
        .find(|(_, cap)| *cap > 0);
        match capped {
            Some((dimension, cap)) => {
                let mut task = A2aTask::new("sim-task", "sim-context", now_unix);
                let _ = task.transition(TaskState::Completed, None, now_unix);
                task.usage = match dimension {
                    "tokens" => Usage { tokens: cap + 1, ..Usage::default() },
                    "cost_cents" => Usage { cost_cents: cap + 1, ..Usage::default() },
                    _ => Usage { tool_calls: cap + 1, ..Usage::default() },
                };
                let refused = matches!(
                    contract.accept(&task, &verified_evidence, now_unix),
                    Err(A2aError::BudgetExhausted { .. })
                );
                verdicts.push(FaultVerdict {
                    fault: DelegationFault::BudgetExhaustion,
                    passed: refused,
                    detail: format!("{dimension} used {} over cap {cap}; acceptance refused={refused}", cap + 1),
                });
            }
            None => verdicts.push(FaultVerdict {
                fault: DelegationFault::BudgetExhaustion,
                passed: false,
                detail: "contract caps no budget dimension (all zero = uncapped); exhaustion cannot be proven".into(),
            }),
        }
    }

    // Evidence gate: completed with no evidence (and with unverified
    // say-so) must be refused for every required criterion.
    {
        let required = contract
            .acceptance_criteria
            .iter()
            .filter(|c| c.required)
            .count();
        if required == 0 {
            verdicts.push(FaultVerdict {
                fault: DelegationFault::EvidenceGate,
                passed: false,
                detail: "contract declares no required acceptance criterion; completed would be accepted on say-so".into(),
            });
        } else {
            let mut task = A2aTask::new("sim-task", "sim-context", now_unix);
            let _ = task.transition(TaskState::Completed, None, now_unix);
            let no_evidence_refused = contract.accept(&task, &[], now_unix).is_err();
            let say_so: Vec<Evidence> = contract
                .acceptance_criteria
                .iter()
                .map(|c| Evidence {
                    criterion_id: c.id.clone(),
                    kind: c.evidence_kind.clone(),
                    summary: "trust me".into(),
                    artifact_id: None,
                    verified: false,
                })
                .collect();
            let say_so_refused = contract.accept(&task, &say_so, now_unix).is_err();
            verdicts.push(FaultVerdict {
                fault: DelegationFault::EvidenceGate,
                passed: no_evidence_refused && say_so_refused,
                detail: format!(
                    "{required} required criteria; no-evidence refused={no_evidence_refused}, unverified say-so refused={say_so_refused}"
                ),
            });
        }
    }

    FailureInjectionReport {
        contract_id: contract.id.clone(),
        verdicts,
    }
}


#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn contract_enforcement_and_subdelegation() {
        let terms = contract();
        terms.validate(1_000).expect("valid");
        assert!(matches!(
            terms.validate(3_000),
            Err(A2aError::DeadlineExceeded { .. })
        ));
        assert!(matches!(
            terms.check_usage(Usage {
                tokens: 10_001,
                cost_cents: 0,
                tool_calls: 0
            }),
            Err(A2aError::BudgetExhausted {
                dimension: "tokens",
                ..
            })
        ));
        assert!(terms.authorize_tool("anything").is_ok());
        let scoped = contract().with_allowed_tools(vec!["read".into()]);
        assert!(scoped.authorize_tool("READ").is_ok() && scoped.authorize_tool("shell").is_err());
        // Approval flag survives delegation; unapproved is refused.
        let gated = contract().requiring_approval();
        assert!(matches!(
            gated.validate(1_000),
            Err(A2aError::ApprovalRequired { .. })
        ));
        let child = gated
            .approve()
            .child_contract(
                "c2",
                "sub",
                "idem-2",
                Usage {
                    tokens: 4_000,
                    cost_cents: 100,
                    tool_calls: 5,
                },
            )
            .expect("child");
        assert!(child.approval_required && child.approved);
        assert_eq!(
            (child.depth, child.max_tokens, child.max_tool_calls),
            (1, 6_000, 15)
        );
        assert_eq!(child.deadline_unix, Some(2_000));
        let grandchild = child
            .child_contract("c3", "sub2", "idem-3", Usage::default())
            .expect("gc");
        assert!(matches!(
            grandchild.child_contract("c4", "sub3", "idem-4", Usage::default()),
            Err(A2aError::DepthExceeded { .. })
        ));
        // Narrowing clamps widening attempts in every dimension.
        let greedy = DelegationContract::new("c9", "peer", "sub", "idem-9")
            .with_budgets(999_999, 0, 999)
            .with_deadline(9_999)
            .with_max_depth(9);
        let narrowed = terms.narrow(&greedy);
        assert_eq!(
            (
                narrowed.max_tokens,
                narrowed.max_cost_cents,
                narrowed.deadline_unix
            ),
            (10_000, 500, Some(2_000))
        );
        assert_eq!(narrowed.max_subdelegation_depth, 2);
        // Metadata round-trip + schema mismatch detection.
        let restored = DelegationContract::from_metadata(&terms.to_metadata()).expect("restore");
        assert_eq!(restored, terms);
        let mut bad = terms.to_metadata();
        bad["protocolVersion"] = json!("9.0.0");
        assert!(matches!(
            DelegationContract::from_metadata(&bad),
            Err(A2aError::SchemaVersionMismatch { .. })
        ));
    }
    #[test]
    fn evidence_before_accept() {
        let terms = contract();
        let mut task = A2aTask::new("t1", "ctx", 100);
        task.state = TaskState::Completed;
        task.usage = Usage {
            tokens: 100,
            cost_cents: 10,
            tool_calls: 2,
        };
        assert!(matches!(
            terms.accept(&task, &[], 1_000),
            Err(A2aError::EvidenceMissing { .. })
        ));
        let unverified = vec![Evidence {
            criterion_id: "tests-green".into(),
            kind: "test-report".into(),
            summary: "trust me".into(),
            artifact_id: None,
            verified: false,
        }];
        assert!(terms.accept(&task, &unverified, 1_000).is_err());
        let wrong_kind = vec![Evidence::verified(
            "tests-green",
            "screenshot",
            "looks green",
        )];
        assert!(terms.accept(&task, &wrong_kind, 1_000).is_err());
        let good = vec![Evidence::verified(
            "tests-green",
            "test-report",
            "42 passed",
        )];
        let report = terms.accept(&task, &good, 1_000).expect("accepted");
        assert!(report.accepted() && report.satisfied == vec!["tests-green".to_string()]);
        task.state = TaskState::Working;
        assert!(terms.accept(&task, &good, 1_000).is_err());
    }

    #[test]
    fn failure_injection_proves_hardened_contract_and_flags_soft_one() {
        let hardened = DelegationContract::new("c1", "root", "coder", "idem-1")
            .with_criteria(vec![AcceptanceCriterion::new(
                "tests",
                "tests pass",
                "test-run",
            )])
            .with_budgets(10_000, 500, 50);
        let report = run_delegation_failure_injection(&hardened, 1_000);
        assert_eq!(report.verdicts.len(), DelegationFault::ALL.len());
        assert!(report.all_passed(), "{:?}", report.lines());
        assert!(report.lines()[0].contains("5/5"));

        let soft = DelegationContract::new("c2", "root", "coder", "");
        let report = run_delegation_failure_injection(&soft, 1_000);
        assert!(!report.all_passed());
        let failed: Vec<&str> = report
            .verdicts
            .iter()
            .filter(|v| !v.passed)
            .map(|v| v.fault.title())
            .collect();
        assert!(failed.contains(&"duplicate delivery"));
        assert!(failed.contains(&"budget exhaustion"));
        assert!(failed.contains(&"evidence gate"));
    }
}
