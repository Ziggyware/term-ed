//! A2A agent roster, delegation graph, contracts, and adversarial
//! verification model (UE-354..UE-356), shared by TUI and desktop.
//! The deterministic spine of agent-native editing: who the agents
//! are, who delegated to whom, what each agent contractually agreed
//! to do, and whether a diff survived adversarial review. No
//! transport, model calls, clock, filesystem, or rendering here —
//! both surfaces paint the same state and every rule is testable.
//! Money is integer cents; a budget cap of `0` means uncapped.
use std::collections::HashSet;
use std::fmt;
/// Roster/contract/persistence failures; parse errors carry a 1-based line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RosterError {
    EmptyId,
    DuplicateId(String),
    DuplicateContractId(String),
    UnknownAgent(String),
    UnknownParent {
        agent_id: String,
        parent_id: String,
    },
    CycleDetected(String),
    InvalidTransition {
        contract_id: String,
        from: String,
        action: String,
    },
    Parse {
        line: usize,
        message: String,
    },
}
impl fmt::Display for RosterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RosterError::EmptyId => write!(f, "id must not be empty"),
            RosterError::DuplicateId(id) => write!(f, "duplicate agent id: {id}"),
            RosterError::DuplicateContractId(id) => write!(f, "duplicate contract id: {id}"),
            RosterError::UnknownAgent(id) => write!(f, "unknown agent: {id}"),
            RosterError::UnknownParent {
                agent_id,
                parent_id,
            } => {
                write!(f, "agent {agent_id} has unknown parent {parent_id}")
            }
            RosterError::CycleDetected(id) => write!(f, "delegation cycle involving agent {id}"),
            RosterError::InvalidTransition {
                contract_id,
                from,
                action,
            } => {
                write!(
                    f,
                    "contract {contract_id}: cannot {action} from state {from}"
                )
            }
            RosterError::Parse { line, message } => write!(f, "line {line}: {message}"),
        }
    }
}
impl std::error::Error for RosterError {}
fn parse_error(line: usize, message: impl Into<String>) -> RosterError {
    RosterError::Parse {
        line,
        message: message.into(),
    }
}
/// Agent role in the delegation graph, with default capabilities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentRole {
    Planner,
    Coder,
    Reviewer,
    Tester,
    Researcher,
    Adversary,
    Root,
}
impl AgentRole {
    pub fn title(self) -> &'static str {
        match self {
            AgentRole::Planner => "Planner",
            AgentRole::Coder => "Coder",
            AgentRole::Reviewer => "Reviewer",
            AgentRole::Tester => "Tester",
            AgentRole::Researcher => "Researcher",
            AgentRole::Adversary => "Adversary",
            AgentRole::Root => "Root",
        }
    }
    pub fn slug(self) -> &'static str {
        match self {
            AgentRole::Planner => "planner",
            AgentRole::Coder => "coder",
            AgentRole::Reviewer => "reviewer",
            AgentRole::Tester => "tester",
            AgentRole::Researcher => "researcher",
            AgentRole::Adversary => "adversary",
            AgentRole::Root => "root",
        }
    }
    pub fn from_slug(slug: &str) -> Option<AgentRole> {
        match slug {
            "planner" => Some(AgentRole::Planner),
            "coder" => Some(AgentRole::Coder),
            "reviewer" => Some(AgentRole::Reviewer),
            "tester" => Some(AgentRole::Tester),
            "researcher" => Some(AgentRole::Researcher),
            "adversary" => Some(AgentRole::Adversary),
            "root" => Some(AgentRole::Root),
            _ => None,
        }
    }
    pub fn default_capabilities(self) -> &'static [&'static str] {
        match self {
            AgentRole::Planner => &["plan", "decompose", "delegate", "estimate"],
            AgentRole::Coder => &["edit", "refactor", "build"],
            AgentRole::Reviewer => &["review", "diff-analysis"],
            AgentRole::Tester => &["test", "verify", "benchmark"],
            AgentRole::Researcher => &["search", "read", "summarize"],
            AgentRole::Adversary => &["attack", "fuzz", "red-team", "verify"],
            AgentRole::Root => &["coordinate", "delegate", "approve", "merge"],
        }
    }
    pub fn can_delegate(self) -> bool {
        matches!(self, AgentRole::Root | AgentRole::Planner)
    }
}
/// Agent lifecycle; `Blocked`/`Failed` carry the reason.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AgentStatus {
    #[default]
    Idle,
    Working,
    Blocked(String),
    Done,
    Failed(String),
}
impl AgentStatus {
    pub fn title(&self) -> String {
        match self {
            AgentStatus::Idle => "idle".to_string(),
            AgentStatus::Working => "working".to_string(),
            AgentStatus::Blocked(reason) => format!("blocked: {reason}"),
            AgentStatus::Done => "done".to_string(),
            AgentStatus::Failed(reason) => format!("failed: {reason}"),
        }
    }
    pub fn is_active(&self) -> bool {
        matches!(self, AgentStatus::Working | AgentStatus::Blocked(_))
    }
    pub fn is_terminal(&self) -> bool {
        matches!(self, AgentStatus::Done | AgentStatus::Failed(_))
    }
    fn kind(&self) -> &'static str {
        match self {
            AgentStatus::Idle => "idle",
            AgentStatus::Working => "working",
            AgentStatus::Blocked(_) => "blocked",
            AgentStatus::Done => "done",
            AgentStatus::Failed(_) => "failed",
        }
    }
    fn detail(&self) -> &str {
        match self {
            AgentStatus::Blocked(reason) | AgentStatus::Failed(reason) => reason,
            _ => "",
        }
    }
    fn from_kind(kind: &str, detail: &str) -> Option<AgentStatus> {
        match kind {
            "idle" => Some(AgentStatus::Idle),
            "working" => Some(AgentStatus::Working),
            "blocked" => Some(AgentStatus::Blocked(detail.to_string())),
            "done" => Some(AgentStatus::Done),
            "failed" => Some(AgentStatus::Failed(detail.to_string())),
            _ => None,
        }
    }
}
/// Token/money budget; cap `0` = uncapped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AgentBudget {
    pub max_tokens: u64,
    pub used_tokens: u64,
    pub max_cost_cents: u64,
    pub used_cost_cents: u64,
}
impl AgentBudget {
    pub fn new(max_tokens: u64, max_cost_cents: u64) -> Self {
        AgentBudget {
            max_tokens,
            used_tokens: 0,
            max_cost_cents,
            used_cost_cents: 0,
        }
    }
    /// Fraction of tightest capped dimension consumed (`0.0..=1.0`).
    pub fn fraction(&self) -> f64 {
        let tokens = if self.max_tokens > 0 {
            self.used_tokens as f64 / self.max_tokens as f64
        } else {
            0.0
        };
        let cost = if self.max_cost_cents > 0 {
            self.used_cost_cents as f64 / self.max_cost_cents as f64
        } else {
            0.0
        };
        tokens.max(cost).clamp(0.0, 1.0)
    }
    pub fn over_budget(&self) -> bool {
        (self.max_tokens > 0 && self.used_tokens > self.max_tokens)
            || (self.max_cost_cents > 0 && self.used_cost_cents > self.max_cost_cents)
    }
    pub fn remaining_tokens(&self) -> Option<u64> {
        (self.max_tokens > 0).then(|| self.max_tokens.saturating_sub(self.used_tokens))
    }
    pub fn remaining_cost_cents(&self) -> Option<u64> {
        (self.max_cost_cents > 0).then(|| self.max_cost_cents.saturating_sub(self.used_cost_cents))
    }
    fn record(&mut self, tokens: u64, cost_cents: u64) {
        self.used_tokens = self.used_tokens.saturating_add(tokens);
        self.used_cost_cents = self.used_cost_cents.saturating_add(cost_cents);
    }
    fn saturating_add(&self, other: &AgentBudget) -> AgentBudget {
        AgentBudget {
            max_tokens: self.max_tokens.saturating_add(other.max_tokens),
            used_tokens: self.used_tokens.saturating_add(other.used_tokens),
            max_cost_cents: self.max_cost_cents.saturating_add(other.max_cost_cents),
            used_cost_cents: self.used_cost_cents.saturating_add(other.used_cost_cents),
        }
    }
    pub fn bar(&self) -> String {
        let filled = ((self.fraction() * 10.0).round() as usize).min(10);
        let mut bar = String::with_capacity(12);
        bar.push('[');
        for cell in 0..10 {
            bar.push(if cell < filled { '#' } else { '-' });
        }
        bar.push(']');
        bar
    }
}
/// One agent. `parent` is the delegator's id (`None` for roots);
/// empty `scoped_tools` inherits the parent chain's scope unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentNode {
    pub id: String,
    pub name: String,
    pub role: AgentRole,
    pub model_hint: String,
    pub parent: Option<String>,
    pub status: AgentStatus,
    pub budget: AgentBudget,
    pub permissions: Vec<String>,
    pub scoped_tools: Vec<String>,
}
impl AgentNode {
    pub fn new(id: impl Into<String>, name: impl Into<String>, role: AgentRole) -> Self {
        AgentNode {
            id: id.into(),
            name: name.into(),
            role,
            model_hint: String::new(),
            parent: None,
            status: AgentStatus::Idle,
            budget: AgentBudget::default(),
            permissions: Vec::new(),
            scoped_tools: Vec::new(),
        }
    }
    pub fn with_parent(mut self, parent: impl Into<String>) -> Self {
        self.parent = Some(parent.into());
        self
    }
    pub fn with_model_hint(mut self, hint: impl Into<String>) -> Self {
        self.model_hint = hint.into();
        self
    }
    pub fn with_budget(mut self, budget: AgentBudget) -> Self {
        self.budget = budget;
        self
    }
    pub fn with_permissions(mut self, permissions: Vec<String>) -> Self {
        self.permissions = permissions;
        self
    }
    pub fn with_scoped_tools(mut self, tools: Vec<String>) -> Self {
        self.scoped_tools = tools;
        self
    }
    pub fn budget_fraction(&self) -> f64 {
        self.budget.fraction()
    }
    pub fn over_budget(&self) -> bool {
        self.budget.over_budget()
    }
}
/// The delegation graph in insertion order; parents always precede
/// children ([`Roster::add`] enforces it), so this is topological.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roster {
    pub nodes: Vec<AgentNode>,
}
impl Roster {
    pub fn new() -> Self {
        Roster { nodes: Vec::new() }
    }
    pub fn len(&self) -> usize {
        self.nodes.len()
    }
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
    pub fn contains(&self, id: &str) -> bool {
        self.nodes.iter().any(|n| n.id == id)
    }
    pub fn get(&self, id: &str) -> Option<&AgentNode> {
        self.nodes.iter().find(|n| n.id == id)
    }
    pub fn get_mut(&mut self, id: &str) -> Option<&mut AgentNode> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }
    /// Add, rejecting empty/duplicate ids, unknown parents, cycles.
    pub fn add(&mut self, node: AgentNode) -> Result<(), RosterError> {
        if node.id.trim().is_empty() {
            return Err(RosterError::EmptyId);
        }
        if self.contains(&node.id) {
            return Err(RosterError::DuplicateId(node.id.clone()));
        }
        if let Some(parent_id) = &node.parent {
            if parent_id == &node.id {
                return Err(RosterError::CycleDetected(node.id.clone()));
            }
            if !self.contains(parent_id) {
                return Err(RosterError::UnknownParent {
                    agent_id: node.id.clone(),
                    parent_id: parent_id.clone(),
                });
            }
            let mut cursor = Some(parent_id.as_str());
            let mut steps = 0usize;
            while let Some(current) = cursor {
                if current == node.id {
                    return Err(RosterError::CycleDetected(node.id.clone()));
                }
                steps += 1;
                if steps > self.nodes.len() + 1 {
                    return Err(RosterError::CycleDetected(node.id.clone()));
                }
                cursor = self.get(current).and_then(|a| a.parent.as_deref());
            }
        }
        self.nodes.push(node);
        Ok(())
    }
    pub fn children_of(&self, id: &str) -> Vec<&AgentNode> {
        self.nodes
            .iter()
            .filter(|n| n.parent.as_deref() == Some(id))
            .collect()
    }
    /// Ancestors of `id`, root first; cycle-safe under direct mutation.
    fn ancestors_of(&self, id: &str) -> Vec<&AgentNode> {
        let mut chain: Vec<&AgentNode> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        seen.insert(id);
        let mut cursor = self.get(id).and_then(|n| n.parent.as_deref());
        while let Some(current) = cursor {
            if !seen.insert(current) {
                break;
            }
            match self.get(current) {
                Some(ancestor) => {
                    chain.push(ancestor);
                    cursor = ancestor.parent.as_deref();
                }
                None => break,
            }
        }
        chain.reverse();
        chain
    }
    /// Indented delegation tree; orphaned/cyclic nodes shown as roots.
    pub fn delegation_tree_lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        let mut visited: HashSet<&str> = HashSet::new();
        for node in &self.nodes {
            let is_root = match &node.parent {
                None => true,
                Some(parent_id) => !self.contains(parent_id),
            };
            if is_root {
                self.push_tree_lines(node, 0, &mut visited, &mut lines);
            }
        }
        for node in &self.nodes {
            if !visited.contains(node.id.as_str()) {
                self.push_tree_lines(node, 0, &mut visited, &mut lines);
            }
        }
        lines
    }
    fn push_tree_lines<'a>(
        &'a self,
        node: &'a AgentNode,
        depth: usize,
        visited: &mut HashSet<&'a str>,
        lines: &mut Vec<String>,
    ) {
        if !visited.insert(node.id.as_str()) {
            return;
        }
        let indent = "  ".repeat(depth);
        let percent = (node.budget_fraction() * 100.0).round() as u64;
        let model = if node.model_hint.is_empty() {
            String::new()
        } else {
            format!(" <{}>", node.model_hint)
        };
        lines.push(format!(
            "{indent}{} [{}]{model} {} {} {percent}% tokens {}/{} cost {}c/{}c ({})",
            node.name,
            node.role.title(),
            node.status.title(),
            node.budget.bar(),
            node.budget.used_tokens,
            node.budget.max_tokens,
            node.budget.used_cost_cents,
            node.budget.max_cost_cents,
            node.id,
        ));
        for child in self.children_of(&node.id) {
            self.push_tree_lines(child, depth + 1, visited, lines);
        }
    }
    pub fn total_budget(&self) -> AgentBudget {
        self.nodes
            .iter()
            .fold(AgentBudget::default(), |t, n| t.saturating_add(&n.budget))
    }
    pub fn active_count(&self) -> usize {
        self.nodes.iter().filter(|n| n.status.is_active()).count()
    }
    /// Remove `id` plus subtree; returns count removed (0 if unknown).
    pub fn remove_subtree(&mut self, id: &str) -> usize {
        if !self.contains(id) {
            return 0;
        }
        let mut doomed: HashSet<String> = HashSet::new();
        let mut stack: Vec<String> = vec![id.to_string()];
        while let Some(current) = stack.pop() {
            if doomed.insert(current.clone()) {
                for child in self.children_of(&current) {
                    stack.push(child.id.clone());
                }
            }
        }
        let before = self.nodes.len();
        self.nodes.retain(|node| !doomed.contains(&node.id));
        before - self.nodes.len()
    }
    pub fn set_status(&mut self, id: &str, status: AgentStatus) -> Result<(), RosterError> {
        match self.get_mut(id) {
            Some(node) => {
                node.status = status;
                Ok(())
            }
            None => Err(RosterError::UnknownAgent(id.to_string())),
        }
    }
    /// Charge usage (saturating); over-budget is Overwatch's call.
    pub fn record_usage(&mut self, id: &str, tokens: u64, cents: u64) -> Result<(), RosterError> {
        match self.get_mut(id) {
            Some(node) => {
                node.budget.record(tokens, cents);
                Ok(())
            }
            None => Err(RosterError::UnknownAgent(id.to_string())),
        }
    }
    /// Effective tool scope: parent-chain scope intersected per level.
    pub fn scoped_tools_for(&self, id: &str) -> Vec<String> {
        let Some(node) = self.get(id) else {
            return Vec::new();
        };
        let mut effective: Option<Vec<String>> = None;
        for ancestor in self.ancestors_of(id) {
            effective = narrow_scope(effective, &ancestor.scoped_tools);
        }
        narrow_scope(effective, &node.scoped_tools).unwrap_or_default()
    }
    /// Whole-graph check for state built by direct `nodes` mutation:
    /// duplicate ids, unknown parents, cycles.
    pub fn validate(&self) -> Result<(), RosterError> {
        let mut seen: HashSet<&str> = HashSet::new();
        for node in &self.nodes {
            if node.id.trim().is_empty() {
                return Err(RosterError::EmptyId);
            }
            if !seen.insert(node.id.as_str()) {
                return Err(RosterError::DuplicateId(node.id.clone()));
            }
        }
        for node in &self.nodes {
            if let Some(parent_id) = &node.parent {
                if !self.contains(parent_id) {
                    return Err(RosterError::UnknownParent {
                        agent_id: node.id.clone(),
                        parent_id: parent_id.clone(),
                    });
                }
            }
            let mut chain_seen: HashSet<&str> = HashSet::new();
            let mut cursor = Some(node.id.as_str());
            while let Some(current) = cursor {
                if !chain_seen.insert(current) {
                    return Err(RosterError::CycleDetected(node.id.clone()));
                }
                cursor = self.get(current).and_then(|a| a.parent.as_deref());
            }
        }
        Ok(())
    }
}
/// Intersect inherited scope (`None` = unrestricted) with one level's
/// declared scope; empty declared inherits unchanged.
fn narrow_scope(inherited: Option<Vec<String>>, declared: &[String]) -> Option<Vec<String>> {
    if declared.is_empty() {
        return inherited;
    }
    match inherited {
        None => Some(declared.to_vec()),
        Some(current) => Some(
            current
                .into_iter()
                .filter(|tool| declared.iter().any(|allowed| allowed == tool))
                .collect(),
        ),
    }
}
/// Contract lifecycle; `Rejected`/`Breached` carry the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContractState {
    Proposed,
    Approved,
    Rejected(String),
    Executing,
    Verifying,
    Fulfilled,
    Breached(String),
}
impl ContractState {
    pub fn title(&self) -> String {
        match self {
            ContractState::Proposed => "proposed".to_string(),
            ContractState::Approved => "approved".to_string(),
            ContractState::Rejected(reason) => format!("rejected: {reason}"),
            ContractState::Executing => "executing".to_string(),
            ContractState::Verifying => "verifying".to_string(),
            ContractState::Fulfilled => "fulfilled".to_string(),
            ContractState::Breached(reason) => format!("breached: {reason}"),
        }
    }
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            ContractState::Rejected(_) | ContractState::Fulfilled | ContractState::Breached(_)
        )
    }
    fn kind(&self) -> &'static str {
        match self {
            ContractState::Proposed => "proposed",
            ContractState::Approved => "approved",
            ContractState::Rejected(_) => "rejected",
            ContractState::Executing => "executing",
            ContractState::Verifying => "verifying",
            ContractState::Fulfilled => "fulfilled",
            ContractState::Breached(_) => "breached",
        }
    }
    fn detail(&self) -> &str {
        match self {
            ContractState::Rejected(reason) | ContractState::Breached(reason) => reason,
            _ => "",
        }
    }
    fn from_kind(kind: &str, detail: &str) -> Option<ContractState> {
        match kind {
            "proposed" => Some(ContractState::Proposed),
            "approved" => Some(ContractState::Approved),
            "rejected" => Some(ContractState::Rejected(detail.to_string())),
            "executing" => Some(ContractState::Executing),
            "verifying" => Some(ContractState::Verifying),
            "fulfilled" => Some(ContractState::Fulfilled),
            "breached" => Some(ContractState::Breached(detail.to_string())),
            _ => None,
        }
    }
}
/// Pre-work agreement: plan, scope, budget, verification criteria.
/// Michael approves/rejects; Overwatch enforces it deterministically.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentContract {
    pub id: String,
    pub agent_id: String,
    pub title: String,
    pub plan_steps: Vec<String>,
    pub scope_paths: Vec<String>,
    pub budget: AgentBudget,
    pub verification_criteria: Vec<String>,
    pub state: ContractState,
}
impl AgentContract {
    pub fn new(
        id: impl Into<String>,
        agent_id: impl Into<String>,
        title: impl Into<String>,
    ) -> Self {
        AgentContract {
            id: id.into(),
            agent_id: agent_id.into(),
            title: title.into(),
            plan_steps: Vec::new(),
            scope_paths: Vec::new(),
            budget: AgentBudget::default(),
            verification_criteria: Vec::new(),
            state: ContractState::Proposed,
        }
    }
    pub fn with_plan_steps(mut self, steps: Vec<String>) -> Self {
        self.plan_steps = steps;
        self
    }
    pub fn with_scope_paths(mut self, paths: Vec<String>) -> Self {
        self.scope_paths = paths;
        self
    }
    pub fn with_budget(mut self, budget: AgentBudget) -> Self {
        self.budget = budget;
        self
    }
    pub fn with_verification_criteria(mut self, criteria: Vec<String>) -> Self {
        self.verification_criteria = criteria;
        self
    }
    fn transition(
        &mut self,
        allowed: bool,
        next: ContractState,
        action: &str,
    ) -> Result<(), RosterError> {
        if allowed {
            self.state = next;
            Ok(())
        } else {
            Err(RosterError::InvalidTransition {
                contract_id: self.id.clone(),
                from: self.state.title(),
                action: action.to_string(),
            })
        }
    }
    /// (Re-)propose: valid from `Proposed` (idempotent submission)
    /// and `Rejected` (resubmission after addressing the objection).
    pub fn propose(&mut self) -> Result<(), RosterError> {
        let allowed = matches!(
            self.state,
            ContractState::Proposed | ContractState::Rejected(_)
        );
        self.transition(allowed, ContractState::Proposed, "propose")
    }
    pub fn approve(&mut self) -> Result<(), RosterError> {
        let allowed = matches!(self.state, ContractState::Proposed);
        self.transition(allowed, ContractState::Approved, "approve")
    }
    pub fn reject(&mut self, reason: impl Into<String>) -> Result<(), RosterError> {
        let allowed = matches!(
            self.state,
            ContractState::Proposed | ContractState::Approved
        );
        self.transition(allowed, ContractState::Rejected(reason.into()), "reject")
    }
    pub fn begin_execution(&mut self) -> Result<(), RosterError> {
        let allowed = matches!(self.state, ContractState::Approved);
        self.transition(allowed, ContractState::Executing, "begin execution")
    }
    pub fn begin_verification(&mut self) -> Result<(), RosterError> {
        let allowed = matches!(self.state, ContractState::Executing);
        self.transition(allowed, ContractState::Verifying, "begin verification")
    }
    pub fn fulfill(&mut self) -> Result<(), RosterError> {
        let allowed = matches!(
            self.state,
            ContractState::Executing | ContractState::Verifying
        );
        self.transition(allowed, ContractState::Fulfilled, "fulfill")
    }
    pub fn breach(&mut self, reason: impl Into<String>) -> Result<(), RosterError> {
        let allowed = matches!(
            self.state,
            ContractState::Approved | ContractState::Executing | ContractState::Verifying
        );
        self.transition(allowed, ContractState::Breached(reason.into()), "breach")
    }
    /// Segment-prefix scope check: `src/core` allows `src/core/mod.rs`,
    /// not `src/core2/mod.rs`; `..` refused, empty scope fails closed.
    pub fn scope_allows(&self, path: &str) -> bool {
        let normalized = normalize_path(path);
        if normalized.is_empty() || has_parent_component(&normalized) {
            return false;
        }
        self.scope_paths.iter().any(|scope| {
            let scope = scope.trim();
            if scope == "*" {
                return true;
            }
            if scope == "." || scope == "./" {
                return !normalized.starts_with('/');
            }
            let scope = normalize_path(scope);
            if scope.is_empty() || has_parent_component(&scope) {
                return false;
            }
            normalized == scope
                || normalized
                    .strip_prefix(&scope)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    }
    /// Deterministic breach detection: token-cap burn and/or touched
    /// paths outside scope. Returns all violations joined, or `None`.
    pub fn check_breach(&self, used_tokens: u64, touched_paths: &[String]) -> Option<String> {
        let mut violations: Vec<String> = Vec::new();
        if self.budget.max_tokens > 0 && used_tokens > self.budget.max_tokens {
            violations.push(format!(
                "budget burn: used {used_tokens} tokens over cap {}",
                self.budget.max_tokens
            ));
        }
        for path in touched_paths {
            if !self.scope_allows(path) {
                violations.push(format!("scope creep: touched {path} outside scope"));
            }
        }
        if violations.is_empty() {
            None
        } else {
            Some(violations.join("; "))
        }
    }
    pub fn summary_lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "Contract {} [{}] agent {}: {}",
            self.id,
            self.state.title(),
            self.agent_id,
            self.title
        )];
        if self.plan_steps.is_empty() {
            lines.push("  plan: (none stated)".into());
        } else {
            lines.push("  plan:".to_string());
            for (index, step) in self.plan_steps.iter().enumerate() {
                lines.push(format!("    {}. {step}", index + 1));
            }
        }
        if self.scope_paths.is_empty() {
            lines.push("  scope: (nothing — fail closed)".into());
        } else {
            lines.push(format!("  scope: {}", self.scope_paths.join(", ")));
        }
        lines.push(format!(
            "  budget: {} tokens {}/{} cost {}c/{}c",
            self.budget.bar(),
            self.budget.used_tokens,
            self.budget.max_tokens,
            self.budget.used_cost_cents,
            self.budget.max_cost_cents
        ));
        if self.verification_criteria.is_empty() {
            lines.push("  verification: (none stated)".into());
        } else {
            lines.push("  verification:".to_string());
            for criterion in &self.verification_criteria {
                lines.push(format!("    - {criterion}"));
            }
        }
        lines
    }
}
/// Forward slashes, no leading `./`, no trailing slash (root kept).
fn normalize_path(path: &str) -> String {
    let mut normalized = path.trim().replace('\\', "/");
    while let Some(rest) = normalized.strip_prefix("./") {
        normalized = rest.to_string();
    }
    while normalized.len() > 1 && normalized.ends_with('/') {
        normalized.pop();
    }
    normalized
}
fn has_parent_component(path: &str) -> bool {
    path.split('/').any(|c| c == "..")
}
/// Finding severity; `Critical`/`High` block the merge gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Severity {
    Critical,
    High,
    Medium,
    Low,
    Info,
}
impl Severity {
    pub fn title(self) -> &'static str {
        match self {
            Severity::Critical => "CRITICAL",
            Severity::High => "HIGH",
            Severity::Medium => "MEDIUM",
            Severity::Low => "LOW",
            Severity::Info => "INFO",
        }
    }
    pub fn rank(self) -> u8 {
        match self {
            Severity::Critical => 0,
            Severity::High => 1,
            Severity::Medium => 2,
            Severity::Low => 3,
            Severity::Info => 4,
        }
    }
    pub fn is_blocking(self) -> bool {
        matches!(self, Severity::Critical | Severity::High)
    }
}
/// One thing the adversary found trying to break a diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub severity: Severity,
    pub title: String,
    pub detail: String,
    pub file: Option<String>,
    pub line: Option<usize>,
}
impl Finding {
    pub fn new(severity: Severity, title: impl Into<String>, detail: impl Into<String>) -> Self {
        Finding {
            severity,
            title: title.into(),
            detail: detail.into(),
            file: None,
            line: None,
        }
    }
    pub fn summary_line(&self) -> String {
        let location = match (&self.file, self.line) {
            (Some(file), Some(line)) => format!(" ({file}:{line})"),
            (Some(file), None) => format!(" ({file})"),
            _ => String::new(),
        };
        if self.detail.is_empty() {
            format!("{}: {}{location}", self.severity.title(), self.title)
        } else {
            format!(
                "{}: {} — {}{location}",
                self.severity.title(),
                self.title,
                self.detail
            )
        }
    }
}
/// The adversary's overall judgement of a diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Verdict {
    Survived,
    SurvivedWithFixes,
    Broken,
}
impl Verdict {
    pub fn title(self) -> &'static str {
        match self {
            Verdict::Survived => "survived",
            Verdict::SurvivedWithFixes => "survived with fixes",
            Verdict::Broken => "broken",
        }
    }
}
/// A completed adversarial review of one target by one reviewer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdversarialReview {
    pub target_summary: String,
    pub reviewer_id: String,
    pub findings: Vec<Finding>,
    pub verdict: Option<Verdict>,
}
impl AdversarialReview {
    pub fn new(target_summary: impl Into<String>, reviewer_id: impl Into<String>) -> Self {
        AdversarialReview {
            target_summary: target_summary.into(),
            reviewer_id: reviewer_id.into(),
            findings: Vec::new(),
            verdict: None,
        }
    }
    /// Parse an adversary's free-text report, tolerantly (models do
    /// not emit schemas reliably):
    /// ```text
    /// TARGET: refactor parser
    /// CRITICAL: unchecked index — panics on empty input (src/parse.rs:42)
    /// - [HIGH] missing test — no coverage for the error path
    /// VERDICT: broken
    /// ```
    pub fn parse_findings(text: &str) -> AdversarialReview {
        let mut review = AdversarialReview::new("", "");
        review.ingest_findings(text);
        review
    }
    /// Merge a streamed chunk: findings append, verdict replaces,
    /// target/reviewer fill only when empty.
    pub fn ingest_findings(&mut self, text: &str) {
        for raw_line in text.lines() {
            let line = strip_list_prefix(raw_line.trim());
            if line.is_empty() {
                continue;
            }
            let upper = line.to_ascii_uppercase();
            if let Some(rest) = strip_keyword(&upper, line, "TARGET") {
                if self.target_summary.is_empty() {
                    self.target_summary = rest.trim().to_string();
                }
            } else if let Some(rest) = strip_keyword(&upper, line, "REVIEWER") {
                if self.reviewer_id.is_empty() {
                    self.reviewer_id = rest.trim().to_string();
                }
            } else if let Some(rest) = strip_keyword(&upper, line, "VERDICT") {
                if let Some(verdict) = parse_verdict(rest) {
                    self.verdict = Some(verdict);
                }
            } else if let Some((severity, rest)) = parse_severity_prefix(line) {
                self.findings.push(parse_finding_body(severity, rest));
            }
        }
    }
    pub fn blocking_count(&self) -> usize {
        self.findings
            .iter()
            .filter(|f| f.severity.is_blocking())
            .count()
    }
    pub fn count_by_severity(&self, severity: Severity) -> usize {
        self.findings
            .iter()
            .filter(|f| f.severity == severity)
            .count()
    }
    /// Merge gate: survived verdict + green build + green tests +
    /// zero blocking findings. A missing verdict never passes.
    pub fn merge_gate_passed(&self, build_ok: bool, tests_ok: bool) -> bool {
        matches!(
            self.verdict,
            Some(Verdict::Survived) | Some(Verdict::SurvivedWithFixes)
        ) && build_ok
            && tests_ok
            && self.blocking_count() == 0
    }
    pub fn summary_lines(&self) -> Vec<String> {
        let verdict = self.verdict.map(|v| v.title()).unwrap_or("no verdict yet");
        let target = if self.target_summary.is_empty() {
            "(unnamed target)"
        } else {
            &self.target_summary
        };
        let reviewer = if self.reviewer_id.is_empty() {
            "(unknown reviewer)"
        } else {
            &self.reviewer_id
        };
        let mut lines = vec![format!(
            "Adversarial review of {target} by {reviewer}: {verdict} ({} findings, {} blocking)",
            self.findings.len(),
            self.blocking_count()
        )];
        let mut sorted: Vec<&Finding> = self.findings.iter().collect();
        sorted.sort_by_key(|finding| finding.severity.rank());
        for finding in sorted {
            lines.push(format!("  {}", finding.summary_line()));
        }
        lines
    }
}
/// Strip a leading `- `, `* `, `• `, or `1. ` / `1) ` list marker.
fn strip_list_prefix(line: &str) -> &str {
    let line = line.trim_start();
    for marker in ["- ", "* ", "• "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return rest.trim_start();
        }
    }
    let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let rest = &line[digits..];
        if let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return rest.trim_start();
        }
    }
    line
}
/// If `line` starts with `KEYWORD` + `:`/`-`/`—`, return the rest of
/// the original line. `upper` is its ASCII-uppercased twin.
fn strip_keyword<'a>(upper: &str, line: &'a str, keyword: &str) -> Option<&'a str> {
    let separator = upper.strip_prefix(keyword)?.chars().next()?;
    if !matches!(separator, ':' | '-' | '—' | '–') {
        return None;
    }
    Some(line[keyword.len() + separator.len_utf8()..].trim_start())
}
fn parse_verdict(text: &str) -> Option<Verdict> {
    let normalized = text.trim().to_ascii_lowercase().replace('_', "-");
    if normalized.contains("survived with fixes")
        || normalized.contains("survived-with-fixes")
        || normalized.contains("survive with fixes")
    {
        Some(Verdict::SurvivedWithFixes)
    } else if normalized.contains("surviv") || normalized.starts_with("pass") {
        Some(Verdict::Survived)
    } else if normalized.contains("broken")
        || normalized.contains("broke")
        || normalized.starts_with("fail")
        || normalized.contains("rejected")
    {
        Some(Verdict::Broken)
    } else {
        None
    }
}
/// Recognize a severity prefix (`CRITICAL:`, `[HIGH]`, `Warning -`,
/// synonyms included); returns severity plus the remaining text.
fn parse_severity_prefix(line: &str) -> Option<(Severity, &str)> {
    const TOKENS: &[(&str, Severity)] = &[
        ("CRITICAL", Severity::Critical),
        ("BLOCKER", Severity::Critical),
        ("HIGH", Severity::High),
        ("MAJOR", Severity::High),
        ("ERROR", Severity::High),
        ("MEDIUM", Severity::Medium),
        ("MODERATE", Severity::Medium),
        ("WARNING", Severity::Medium),
        ("WARN", Severity::Medium),
        ("LOW", Severity::Low),
        ("MINOR", Severity::Low),
        ("INFO", Severity::Info),
        ("NOTE", Severity::Info),
    ];
    let unbracketed = line.strip_prefix('[').unwrap_or(line);
    let upper = unbracketed.to_ascii_uppercase();
    for (token, severity) in TOKENS {
        let Some(rest_upper) = upper.strip_prefix(token) else {
            continue;
        };
        // Word boundary required so "Highlight:" is not HIGH.
        if !matches!(
            rest_upper.chars().next(),
            Some(':' | '-' | ']' | ')' | ' ' | '\t' | '—' | '–')
        ) {
            continue;
        }
        let rest = unbracketed[token.len()..]
            .trim_start_matches([':', '-', ']', ')', ' ', '\t', '—', '–']);
        return Some((*severity, rest.trim_start()));
    }
    None
}
fn parse_finding_body(severity: Severity, body: &str) -> Finding {
    let (body, file, line) = extract_location(body.trim());
    let (title, detail) = split_title_detail(&body);
    Finding {
        severity,
        title,
        detail,
        file,
        line,
    }
}
fn split_title_detail(body: &str) -> (String, String) {
    for separator in [" — ", " – ", " -- ", " - "] {
        if let Some((title, detail)) = body.split_once(separator) {
            return (title.trim().to_string(), detail.trim().to_string());
        }
    }
    (body.trim().to_string(), String::new())
}
/// Pull a trailing `(path:line)` / `at path:line` off a finding body;
/// only path-shaped tokens qualify, so prose stays in the text.
fn extract_location(body: &str) -> (String, Option<String>, Option<usize>) {
    if body.ends_with(')') {
        if let Some(open) = body.rfind('(') {
            let inside = body[open + 1..body.len() - 1].trim();
            if let Some((file, line)) = parse_location_token(inside) {
                return (body[..open].trim_end().to_string(), Some(file), line);
            }
        }
    }
    if let Some(at) = body.rfind(" at ") {
        let tail = body[at + 4..].trim().trim_end_matches(['.', ',']);
        if let Some((file, line)) = parse_location_token(tail) {
            return (body[..at].trim_end().to_string(), Some(file), line);
        }
    }
    (body.to_string(), None, None)
}
fn parse_location_token(token: &str) -> Option<(String, Option<usize>)> {
    if token.is_empty() || token.contains(char::is_whitespace) {
        return None;
    }
    if let Some((file, line_text)) = token.rsplit_once(':') {
        if !line_text.is_empty()
            && line_text.chars().all(|c| c.is_ascii_digit())
            && (file.contains('/') || file.contains('.'))
        {
            return Some((file.to_string(), line_text.parse::<usize>().ok()));
        }
    }
    if token.contains('/') || token.contains('.') {
        return Some((token.to_string(), None));
    }
    None
}
pub const ROSTER_FORMAT_HEADER: &str = "term-ed-agent-roster v1";
/// Roster plus contracts: the unit that persists across sessions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RosterSnapshot {
    pub roster: Roster,
    pub contracts: Vec<AgentContract>,
}
impl RosterSnapshot {
    pub fn new(roster: Roster, contracts: Vec<AgentContract>) -> Self {
        RosterSnapshot { roster, contracts }
    }
    pub fn contract(&self, id: &str) -> Option<&AgentContract> {
        self.contracts.iter().find(|c| c.id == id)
    }
    pub fn contract_mut(&mut self, id: &str) -> Option<&mut AgentContract> {
        self.contracts.iter_mut().find(|c| c.id == id)
    }
    pub fn contracts_for(&self, agent_id: &str) -> Vec<&AgentContract> {
        self.contracts
            .iter()
            .filter(|c| c.agent_id == agent_id)
            .collect()
    }
    /// Tab-separated records with `\`, tab, newline, CR escaped, so
    /// arbitrary names/reasons/plan steps round-trip exactly.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        out.push_str(ROSTER_FORMAT_HEADER);
        out.push('\n');
        for node in &self.roster.nodes {
            out.push_str(&join_fields(&[
                "node",
                &node.id,
                &node.name,
                node.role.slug(),
                &node.model_hint,
                node.parent.as_deref().unwrap_or(""),
                node.status.kind(),
                node.status.detail(),
                &node.budget.max_tokens.to_string(),
                &node.budget.used_tokens.to_string(),
                &node.budget.max_cost_cents.to_string(),
                &node.budget.used_cost_cents.to_string(),
            ]));
            for permission in &node.permissions {
                out.push_str(&join_fields(&["perm", &node.id, permission]));
            }
            for tool in &node.scoped_tools {
                out.push_str(&join_fields(&["tool", &node.id, tool]));
            }
        }
        for contract in &self.contracts {
            out.push_str(&join_fields(&[
                "contract",
                &contract.id,
                &contract.agent_id,
                &contract.title,
                contract.state.kind(),
                contract.state.detail(),
                &contract.budget.max_tokens.to_string(),
                &contract.budget.used_tokens.to_string(),
                &contract.budget.max_cost_cents.to_string(),
                &contract.budget.used_cost_cents.to_string(),
            ]));
            for step in &contract.plan_steps {
                out.push_str(&join_fields(&["plan", &contract.id, step]));
            }
            for scope in &contract.scope_paths {
                out.push_str(&join_fields(&["scope", &contract.id, scope]));
            }
            for criterion in &contract.verification_criteria {
                out.push_str(&join_fields(&["criterion", &contract.id, criterion]));
            }
        }
        out.push_str("end\n");
        out
    }
    /// Parse the line format; corruption errors with the 1-based line
    /// number — never a panic, never a silent partial load.
    pub fn from_text(text: &str) -> Result<RosterSnapshot, RosterError> {
        let mut snapshot = RosterSnapshot::default();
        let (mut saw_header, mut saw_end, mut last_line) = (false, false, 0usize);
        for (index, raw_line) in text.lines().enumerate() {
            let line_number = index + 1;
            last_line = line_number;
            let raw_line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            if !saw_header {
                if raw_line.trim().is_empty() {
                    continue;
                }
                if raw_line != ROSTER_FORMAT_HEADER {
                    return Err(parse_error(
                        line_number,
                        format!("expected header {ROSTER_FORMAT_HEADER:?}"),
                    ));
                }
                saw_header = true;
                continue;
            }
            if saw_end {
                if raw_line.trim().is_empty() {
                    continue;
                }
                return Err(parse_error(line_number, "content after end record"));
            }
            if raw_line == "end" {
                saw_end = true;
                continue;
            }
            if raw_line.trim().is_empty() {
                continue;
            }
            let fields = split_fields(raw_line, line_number)?;
            let kind = fields.first().map(String::as_str).unwrap_or("");
            match kind {
                "node" => {
                    expect_fields(&fields, 12, line_number, kind)?;
                    let role = AgentRole::from_slug(&fields[3]).ok_or_else(|| {
                        parse_error(line_number, format!("unknown role {:?}", fields[3]))
                    })?;
                    let status =
                        AgentStatus::from_kind(&fields[6], &fields[7]).ok_or_else(|| {
                            parse_error(line_number, format!("unknown status {:?}", fields[6]))
                        })?;
                    let node = AgentNode {
                        id: fields[1].clone(),
                        name: fields[2].clone(),
                        role,
                        model_hint: fields[4].clone(),
                        parent: if fields[5].is_empty() {
                            None
                        } else {
                            Some(fields[5].clone())
                        },
                        status,
                        budget: parse_budget(&fields[8..12], line_number)?,
                        permissions: Vec::new(),
                        scoped_tools: Vec::new(),
                    };
                    snapshot
                        .roster
                        .add(node)
                        .map_err(|e| parse_error(line_number, e.to_string()))?;
                }
                "perm" | "tool" => {
                    expect_fields(&fields, 3, line_number, kind)?;
                    let node = snapshot.roster.get_mut(&fields[1]).ok_or_else(|| {
                        parse_error(
                            line_number,
                            format!("{kind} for unknown agent {:?}", fields[1]),
                        )
                    })?;
                    if kind == "perm" {
                        node.permissions.push(fields[2].clone());
                    } else {
                        node.scoped_tools.push(fields[2].clone());
                    }
                }
                "contract" => {
                    expect_fields(&fields, 10, line_number, kind)?;
                    if fields[1].trim().is_empty() {
                        return Err(parse_error(line_number, "contract id is empty"));
                    }
                    if snapshot.contract(&fields[1]).is_some() {
                        return Err(parse_error(
                            line_number,
                            RosterError::DuplicateContractId(fields[1].clone()).to_string(),
                        ));
                    }
                    if !snapshot.roster.contains(&fields[2]) {
                        return Err(parse_error(
                            line_number,
                            format!("contract for unknown agent {:?}", fields[2]),
                        ));
                    }
                    let state =
                        ContractState::from_kind(&fields[4], &fields[5]).ok_or_else(|| {
                            parse_error(
                                line_number,
                                format!("unknown contract state {:?}", fields[4]),
                            )
                        })?;
                    snapshot.contracts.push(AgentContract {
                        id: fields[1].clone(),
                        agent_id: fields[2].clone(),
                        title: fields[3].clone(),
                        plan_steps: Vec::new(),
                        scope_paths: Vec::new(),
                        budget: parse_budget(&fields[6..10], line_number)?,
                        verification_criteria: Vec::new(),
                        state,
                    });
                }
                "plan" | "scope" | "criterion" => {
                    expect_fields(&fields, 3, line_number, kind)?;
                    let contract = snapshot.contract_mut(&fields[1]).ok_or_else(|| {
                        parse_error(
                            line_number,
                            format!("{kind} for unknown contract {:?}", fields[1]),
                        )
                    })?;
                    match kind {
                        "plan" => contract.plan_steps.push(fields[2].clone()),
                        "scope" => contract.scope_paths.push(fields[2].clone()),
                        _ => contract.verification_criteria.push(fields[2].clone()),
                    }
                }
                other => {
                    return Err(parse_error(
                        line_number,
                        format!("unknown record kind {other:?}"),
                    ));
                }
            }
        }
        if !saw_header {
            return Err(parse_error(1, "missing header"));
        }
        if !saw_end {
            return Err(parse_error(
                last_line.max(1),
                "missing end record (truncated file?)",
            ));
        }
        snapshot
            .roster
            .validate()
            .map_err(|e| parse_error(last_line.max(1), e.to_string()))?;
        Ok(snapshot)
    }
}
impl Roster {
    pub fn to_text(&self) -> String {
        RosterSnapshot::new(self.clone(), Vec::new()).to_text()
    }
    /// Parse a roster-only document; documents carrying contracts are
    /// rejected rather than silently dropping them.
    pub fn from_text(text: &str) -> Result<Roster, RosterError> {
        let snapshot = RosterSnapshot::from_text(text)?;
        if !snapshot.contracts.is_empty() {
            return Err(parse_error(
                1,
                "document contains contracts; use RosterSnapshot::from_text",
            ));
        }
        Ok(snapshot.roster)
    }
}
fn expect_fields(
    fields: &[String],
    expected: usize,
    line: usize,
    kind: &str,
) -> Result<(), RosterError> {
    if fields.len() == expected {
        Ok(())
    } else {
        Err(parse_error(
            line,
            format!(
                "{kind} record needs {expected} fields, found {}",
                fields.len()
            ),
        ))
    }
}
fn parse_budget(fields: &[String], line: usize) -> Result<AgentBudget, RosterError> {
    let mut numbers = [0u64; 4];
    for (slot, field) in numbers.iter_mut().zip(fields.iter()) {
        *slot = field.parse::<u64>().map_err(|_| {
            parse_error(line, format!("expected unsigned integer, found {field:?}"))
        })?;
    }
    Ok(AgentBudget {
        max_tokens: numbers[0],
        used_tokens: numbers[1],
        max_cost_cents: numbers[2],
        used_cost_cents: numbers[3],
    })
}
fn escape_field(field: &str) -> String {
    let mut escaped = String::with_capacity(field.len());
    for ch in field.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '\t' => escaped.push_str("\\t"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            other => escaped.push(other),
        }
    }
    escaped
}
fn unescape_field(field: &str, line: usize) -> Result<String, RosterError> {
    let mut unescaped = String::with_capacity(field.len());
    let mut chars = field.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            unescaped.push(ch);
            continue;
        }
        match chars.next() {
            Some('\\') => unescaped.push('\\'),
            Some('t') => unescaped.push('\t'),
            Some('n') => unescaped.push('\n'),
            Some('r') => unescaped.push('\r'),
            Some(other) => {
                return Err(parse_error(
                    line,
                    format!("unknown escape sequence \\{other}"),
                ));
            }
            None => return Err(parse_error(line, "trailing backslash in field")),
        }
    }
    Ok(unescaped)
}
fn join_fields(fields: &[&str]) -> String {
    let mut line = fields
        .iter()
        .map(|f| escape_field(f))
        .collect::<Vec<String>>()
        .join("\t");
    line.push('\n');
    line
}
fn split_fields(line: &str, line_number: usize) -> Result<Vec<String>, RosterError> {
    line.split('\t')
        .map(|f| unescape_field(f, line_number))
        .collect()
}
/// Health of an external (A2A) agent as last probed. `Unknown` is
/// routable only when nothing healthier exists; `Unhealthy` never is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AgentHealth {
    Healthy,
    Degraded,
    Unhealthy,
    #[default]
    Unknown,
}
impl AgentHealth {
    pub fn title(self) -> &'static str {
        match self {
            AgentHealth::Healthy => "healthy",
            AgentHealth::Degraded => "degraded",
            AgentHealth::Unhealthy => "unhealthy",
            AgentHealth::Unknown => "unknown",
        }
    }
    /// Lower is better; the primary routing key.
    pub fn rank(self) -> u8 {
        match self {
            AgentHealth::Healthy => 0,
            AgentHealth::Degraded => 1,
            AgentHealth::Unknown => 2,
            AgentHealth::Unhealthy => 3,
        }
    }
    pub fn is_routable(self) -> bool {
        !matches!(self, AgentHealth::Unhealthy)
    }
}
/// One external agent (discovered over A2A) mirrored into the roster:
/// capability tags + skill ids for routing, health/latency from
/// probes. Time is caller-supplied unix seconds, as everywhere here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalAgentEntry {
    pub agent_id: String,
    pub name: String,
    pub endpoint: String,
    pub role: AgentRole,
    pub capability_tags: Vec<String>,
    pub skill_ids: Vec<String>,
    pub protocol_version: String,
    pub health: AgentHealth,
    pub latency_ms: Option<u64>,
    pub consecutive_failures: u32,
    pub last_seen_unix: Option<i64>,
}
impl ExternalAgentEntry {
    pub fn new(
        agent_id: impl Into<String>,
        name: impl Into<String>,
        endpoint: impl Into<String>,
    ) -> Self {
        ExternalAgentEntry {
            agent_id: agent_id.into(),
            name: name.into(),
            endpoint: endpoint.into(),
            role: AgentRole::Researcher,
            capability_tags: Vec::new(),
            skill_ids: Vec::new(),
            protocol_version: String::new(),
            health: AgentHealth::Unknown,
            latency_ms: None,
            consecutive_failures: 0,
            last_seen_unix: None,
        }
    }
    pub fn with_role(mut self, role: AgentRole) -> Self {
        self.role = role;
        self
    }
    pub fn with_tags(mut self, tags: Vec<String>) -> Self {
        self.capability_tags = tags;
        self
    }
    pub fn with_skills(mut self, skills: Vec<String>) -> Self {
        self.skill_ids = skills;
        self
    }
    /// Record one probe outcome. Three straight failures mark the
    /// agent unhealthy; one success restores healthy and clears the
    /// streak. Latency is an EWMA (3:1) so one spike cannot reroute.
    pub fn record_probe(&mut self, success: bool, latency_ms: Option<u64>, now_unix: i64) {
        self.last_seen_unix = Some(now_unix);
        if success {
            self.consecutive_failures = 0;
            self.health = AgentHealth::Healthy;
            if let Some(sample) = latency_ms {
                self.latency_ms = Some(match self.latency_ms {
                    Some(previous) => (previous.saturating_mul(3) + sample) / 4,
                    None => sample,
                });
            }
        } else {
            self.consecutive_failures = self.consecutive_failures.saturating_add(1);
            self.health = if self.consecutive_failures >= 3 {
                AgentHealth::Unhealthy
            } else {
                AgentHealth::Degraded
            };
        }
    }
    /// Case-insensitive exact match on skill id or capability tag;
    /// empty query matches everything (unfiltered routing).
    pub fn matches_skill(&self, skill: &str) -> bool {
        let needle = skill.trim();
        if needle.is_empty() {
            return true;
        }
        self.skill_ids
            .iter()
            .chain(self.capability_tags.iter())
            .any(|candidate| candidate.eq_ignore_ascii_case(needle))
    }
    pub fn is_stale(&self, now_unix: i64, max_age_secs: i64) -> bool {
        match self.last_seen_unix {
            Some(seen) => now_unix.saturating_sub(seen) > max_age_secs,
            None => true,
        }
    }
    /// Routing order key: health, then latency (unknown last), then
    /// id for determinism. Lower wins.
    pub fn routing_key(&self) -> (u8, u64, &str) {
        (
            self.health.rank(),
            self.latency_ms.unwrap_or(u64::MAX),
            self.agent_id.as_str(),
        )
    }
    /// The roster node mirroring this entry; tags become permissions
    /// so both surfaces can show what the external agent may do.
    pub fn to_agent_node(&self, parent: Option<&str>) -> AgentNode {
        let mut node = AgentNode::new(self.agent_id.clone(), self.name.clone(), self.role)
            .with_model_hint(self.endpoint.clone())
            .with_permissions(self.capability_tags.clone());
        if let Some(parent_id) = parent {
            node = node.with_parent(parent_id.to_string());
        }
        node.status = match self.health {
            AgentHealth::Healthy | AgentHealth::Degraded => AgentStatus::Idle,
            AgentHealth::Unknown => AgentStatus::Blocked("not probed yet".to_string()),
            AgentHealth::Unhealthy => AgentStatus::Failed(format!(
                "{} consecutive probe failures",
                self.consecutive_failures
            )),
        };
        node
    }
    pub fn summary_line(&self) -> String {
        let latency = self
            .latency_ms
            .map(|ms| format!("{ms}ms"))
            .unwrap_or_else(|| "?ms".to_string());
        format!(
            "{} [{}] {} {} skills=[{}] tags=[{}] ({})",
            self.name,
            self.role.title(),
            self.health.title(),
            latency,
            self.skill_ids.join(","),
            self.capability_tags.join(","),
            self.agent_id,
        )
    }
}
/// Registry of external agents alongside the delegation [`Roster`]:
/// upsert on rediscovery, route by skill to the healthiest fastest.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExternalRoster {
    pub entries: Vec<ExternalAgentEntry>,
}
impl ExternalRoster {
    pub fn new() -> Self {
        ExternalRoster {
            entries: Vec::new(),
        }
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn get(&self, agent_id: &str) -> Option<&ExternalAgentEntry> {
        self.entries.iter().find(|e| e.agent_id == agent_id)
    }
    pub fn get_mut(&mut self, agent_id: &str) -> Option<&mut ExternalAgentEntry> {
        self.entries.iter_mut().find(|e| e.agent_id == agent_id)
    }
    /// Insert or refresh an entry. Rediscovery updates identity,
    /// tags, skills and endpoint but preserves probe history, so a
    /// flapping agent cannot launder its failure streak by
    /// re-announcing its card. Returns true when newly added.
    pub fn upsert(&mut self, entry: ExternalAgentEntry) -> Result<bool, RosterError> {
        if entry.agent_id.trim().is_empty() {
            return Err(RosterError::EmptyId);
        }
        match self.get_mut(&entry.agent_id) {
            Some(existing) => {
                existing.name = entry.name;
                existing.endpoint = entry.endpoint;
                existing.role = entry.role;
                existing.capability_tags = entry.capability_tags;
                existing.skill_ids = entry.skill_ids;
                existing.protocol_version = entry.protocol_version;
                Ok(false)
            }
            None => {
                self.entries.push(entry);
                Ok(true)
            }
        }
    }
    pub fn remove(&mut self, agent_id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.agent_id != agent_id);
        self.entries.len() != before
    }
    /// All routable entries matching `skill`, best first.
    pub fn route_all(&self, skill: &str) -> Vec<&ExternalAgentEntry> {
        let mut matches: Vec<&ExternalAgentEntry> = self
            .entries
            .iter()
            .filter(|e| e.health.is_routable() && e.matches_skill(skill))
            .collect();
        matches.sort_by(|a, b| a.routing_key().cmp(&b.routing_key()));
        matches
    }
    /// The single best agent for `skill`, if any is routable.
    pub fn route(&self, skill: &str) -> Option<&ExternalAgentEntry> {
        self.route_all(skill).into_iter().next()
    }
    /// Drop entries not seen within `max_age_secs`; returns count.
    pub fn prune_stale(&mut self, now_unix: i64, max_age_secs: i64) -> usize {
        let before = self.entries.len();
        self.entries.retain(|e| !e.is_stale(now_unix, max_age_secs));
        before - self.entries.len()
    }
    /// Mirror every entry into the delegation roster (missing nodes
    /// added under `parent`; existing nodes keep their budget and
    /// status history). Returns how many nodes were added.
    pub fn sync_into_roster(
        &self,
        roster: &mut Roster,
        parent: Option<&str>,
    ) -> Result<usize, RosterError> {
        let mut added = 0;
        for entry in &self.entries {
            if !roster.contains(&entry.agent_id) {
                roster.add(entry.to_agent_node(parent))?;
                added += 1;
            }
        }
        Ok(added)
    }
    pub fn summary_lines(&self) -> Vec<String> {
        let mut sorted: Vec<&ExternalAgentEntry> = self.entries.iter().collect();
        sorted.sort_by(|a, b| a.routing_key().cmp(&b.routing_key()));
        sorted.iter().map(|e| e.summary_line()).collect()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample_roster() -> Roster {
        let mut roster = Roster::new();
        roster
            .add(
                AgentNode::new("root", "Root", AgentRole::Root)
                    .with_model_hint("big-model")
                    .with_budget(AgentBudget::new(100_000, 5_000))
                    .with_scoped_tools(vec!["read".into(), "edit".into(), "shell".into()]),
            )
            .expect("root");
        roster
            .add(
                AgentNode::new("coder-1", "Coder One", AgentRole::Coder)
                    .with_parent("root")
                    .with_budget(AgentBudget::new(10_000, 500))
                    .with_scoped_tools(vec!["read".into(), "edit".into()]),
            )
            .expect("coder");
        roster
            .add(AgentNode::new("tester-1", "Tester One", AgentRole::Tester).with_parent("coder-1"))
            .expect("tester");
        roster
    }
    #[test]
    fn roles_and_roster_guards() {
        assert_eq!(AgentRole::Planner.title(), "Planner");
        assert!(AgentRole::Planner.can_delegate() && AgentRole::Root.can_delegate());
        assert!(!AgentRole::Coder.can_delegate() && !AgentRole::Adversary.can_delegate());
        assert!(
            AgentRole::Adversary
                .default_capabilities()
                .contains(&"red-team")
        );
        for role in [
            AgentRole::Planner,
            AgentRole::Coder,
            AgentRole::Reviewer,
            AgentRole::Tester,
            AgentRole::Researcher,
            AgentRole::Adversary,
            AgentRole::Root,
        ] {
            assert_eq!(AgentRole::from_slug(role.slug()), Some(role));
        }
        assert_eq!(AgentRole::from_slug("overlord"), None);
        let mut roster = sample_roster();
        assert_eq!(
            roster.add(AgentNode::new("root", "Again", AgentRole::Root)),
            Err(RosterError::DuplicateId("root".into()))
        );
        assert!(matches!(
            roster.add(AgentNode::new("orphan", "O", AgentRole::Coder).with_parent("nobody")),
            Err(RosterError::UnknownParent { .. })
        ));
        assert_eq!(
            roster.add(AgentNode::new("selfish", "S", AgentRole::Planner).with_parent("selfish")),
            Err(RosterError::CycleDetected("selfish".into()))
        );
        assert_eq!(
            roster.add(AgentNode::new("  ", "Blank", AgentRole::Coder)),
            Err(RosterError::EmptyId)
        );
        assert_eq!(roster.len(), 3);
    }
    #[test]
    fn scope_narrows_and_usage_tracks() {
        let mut roster = sample_roster();
        assert_eq!(
            roster.scoped_tools_for("root"),
            vec!["read", "edit", "shell"]
        );
        assert_eq!(roster.scoped_tools_for("coder-1"), vec!["read", "edit"]); // shell withheld
        assert_eq!(roster.scoped_tools_for("tester-1"), vec!["read", "edit"]); // empty = inherit
        assert!(roster.scoped_tools_for("ghost").is_empty());
        roster.record_usage("coder-1", 12_000, 100).expect("usage");
        let coder = roster.get("coder-1").expect("coder");
        assert!(coder.over_budget() && coder.budget_fraction() == 1.0);
        assert_eq!(coder.budget.remaining_tokens(), Some(0));
        assert!(matches!(
            roster.record_usage("ghost", 1, 1),
            Err(RosterError::UnknownAgent(_))
        ));
        roster
            .set_status("coder-1", AgentStatus::Working)
            .expect("status");
        roster
            .set_status("tester-1", AgentStatus::Blocked("waiting".into()))
            .expect("status");
        assert_eq!(roster.active_count(), 2);
        assert_eq!(
            (
                roster.total_budget().max_tokens,
                roster.total_budget().used_tokens
            ),
            (110_000, 12_000)
        );
        assert_eq!(roster.children_of("root").len(), 1);
        let lines = roster.delegation_tree_lines();
        assert!(lines[0].starts_with("Root [Root]") && lines[0].contains("[----------] 0%"));
        assert!(lines[1].starts_with("  Coder One [Coder]"));
        assert!(lines[2].starts_with("    Tester One [Tester]"));
        assert_eq!(roster.remove_subtree("coder-1"), 2);
        assert_eq!((roster.len(), roster.remove_subtree("coder-1")), (1, 0));
    }
    #[test]
    fn contract_lifecycle_scope_and_breach() {
        let mut contract = AgentContract::new("c1", "coder-1", "Fix parser");
        assert!(contract.begin_execution().is_err());
        contract.approve().expect("approve");
        assert!(contract.approve().is_err());
        contract.begin_execution().expect("execute");
        assert!(contract.reject("too late").is_err());
        contract.begin_verification().expect("verify");
        contract.fulfill().expect("fulfill");
        assert!(contract.state.is_terminal() && contract.propose().is_err());
        let mut rejected = AgentContract::new("c2", "coder-1", "Rewrite all");
        rejected.reject("scope too broad").expect("reject");
        rejected.propose().expect("re-propose");
        assert_eq!(rejected.state, ContractState::Proposed);
        let scoped = AgentContract::new("c3", "coder-1", "Work")
            .with_scope_paths(vec!["src/core".into(), "docs".into()])
            .with_budget(AgentBudget::new(1_000, 0));
        assert!(scoped.scope_allows("src/core") && scoped.scope_allows("src/core/agent_roster.rs"));
        assert!(scoped.scope_allows("./src\\core\\mod.rs"));
        assert!(
            !scoped.scope_allows("src/core2/mod.rs")
                && !scoped.scope_allows("src/core/../secret.rs")
        );
        assert!(!scoped.scope_allows("Cargo.toml"));
        assert!(!AgentContract::new("c4", "coder-1", "None").scope_allows("src/core/mod.rs"));
        let star = AgentContract::new("c5", "coder-1", "All").with_scope_paths(vec!["*".into()]);
        assert!(star.scope_allows("anything/at/all.rs") && !star.scope_allows("../escape.rs"));
        assert_eq!(scoped.check_breach(500, &["src/core/mod.rs".into()]), None);
        let breach = scoped
            .check_breach(2_000, &["src/main.rs".into()])
            .expect("breach");
        assert!(breach.contains("budget burn") && breach.contains("scope creep"));
        assert!(scoped.summary_lines()[0].contains("Contract c3"));
    }
    #[test]
    fn adversarial_parser_and_merge_gate() {
        let review = AdversarialReview::parse_findings(
            "TARGET: parser refactor\nREVIEWER: adversary-1\nSome prose the model added.\n\
             CRITICAL: unchecked index — panics on empty input (src/parse.rs:42)\n\
             - [HIGH] missing test - no coverage for the error path\n\
             2. WARNING: slow path (src/parse.rs)\nHighlight: not a finding\nVERDICT: broken\n",
        );
        assert_eq!(
            (review.target_summary.as_str(), review.reviewer_id.as_str()),
            ("parser refactor", "adversary-1")
        );
        assert_eq!(review.findings.len(), 3);
        assert_eq!(review.findings[0].severity, Severity::Critical);
        assert_eq!(
            (
                review.findings[0].title.as_str(),
                review.findings[0].detail.as_str()
            ),
            ("unchecked index", "panics on empty input")
        );
        assert_eq!(review.findings[0].file.as_deref(), Some("src/parse.rs"));
        assert_eq!(review.findings[0].line, Some(42));
        assert_eq!(review.findings[1].severity, Severity::High);
        assert_eq!(
            (review.findings[2].severity, review.findings[2].line),
            (Severity::Medium, None)
        );
        assert_eq!(
            (review.verdict, review.blocking_count()),
            (Some(Verdict::Broken), 2)
        );
        let clean = AdversarialReview::parse_findings(
            "LOW: naming — could be clearer\nVERDICT: survived with fixes\n",
        );
        assert!(clean.merge_gate_passed(true, true));
        assert!(!clean.merge_gate_passed(false, true) && !clean.merge_gate_passed(true, false));
        let blocked = AdversarialReview::parse_findings(
            "HIGH: race — two writers, one buffer\nVERDICT: survived\n",
        );
        assert!(!blocked.merge_gate_passed(true, true));
        let silent = AdversarialReview::parse_findings("looks fine to me");
        assert_eq!(silent.verdict, None);
        assert!(!silent.merge_gate_passed(true, true));
    }
    #[test]
    fn persistence_round_trip_and_corruption() {
        let mut roster = sample_roster();
        roster
            .set_status(
                "tester-1",
                AgentStatus::Blocked("waiting on\tbuild\n42".into()),
            )
            .expect("status");
        if let Some(coder) = roster.get_mut("coder-1") {
            coder.permissions = vec!["edit:src".into(), "run:tests".into()];
        }
        let mut contract = AgentContract::new("c1", "coder-1", "Fix \\ parser")
            .with_plan_steps(vec!["read code".into(), "patch\tit".into()])
            .with_scope_paths(vec!["src/core".into()])
            .with_budget(AgentBudget::new(10_000, 500))
            .with_verification_criteria(vec!["build green".into()]);
        contract.approve().expect("approve");
        contract.begin_execution().expect("execute");
        let snapshot = RosterSnapshot::new(roster, vec![contract]);
        let text = snapshot.to_text();
        assert_eq!(
            RosterSnapshot::from_text(&text).expect("round-trip"),
            snapshot
        );
        assert_eq!(snapshot.contracts_for("coder-1").len(), 1);
        assert_eq!(
            Roster::from_text(&snapshot.roster.to_text()).expect("roster"),
            snapshot.roster
        );
        assert!(Roster::from_text(&text).is_err()); // never silently drop contracts
        assert!(matches!(
            RosterSnapshot::from_text(""),
            Err(RosterError::Parse { line: 1, .. })
        ));
        for corrupt in [
            "term-ed-agent-roster v1\nnode\tonly\nend\n",
            "term-ed-agent-roster v1\nbogus\tx\nend\n",
            "term-ed-agent-roster v1\nperm\tghost\tedit\nend\n",
            "term-ed-agent-roster v1\nnode\ta\\q\tA\troot\t\t\tidle\t\t0\t0\t0\t0\nend\n",
        ] {
            assert!(
                matches!(
                    RosterSnapshot::from_text(corrupt),
                    Err(RosterError::Parse { line: 2, .. })
                ),
                "{corrupt:?}"
            );
        }
        assert!(matches!(
            RosterSnapshot::from_text("term-ed-agent-roster v1\n"),
            Err(RosterError::Parse { .. })
        ));
    }
}
#[cfg(test)]
mod external_tests {
    use super::*;
    fn entry(id: &str, skills: &[&str], tags: &[&str]) -> ExternalAgentEntry {
        ExternalAgentEntry::new(id, id, format!("https://{id}.example"))
            .with_skills(skills.iter().map(|s| s.to_string()).collect())
            .with_tags(tags.iter().map(|s| s.to_string()).collect())
    }
    #[test]
    fn external_routing_health_and_latency() {
        let mut external = ExternalRoster::new();
        assert!(
            external
                .upsert(entry("slow", &["review"], &[]))
                .expect("add")
        );
        assert!(
            external
                .upsert(entry("fast", &["Review"], &["code"]))
                .expect("add")
        );
        assert!(
            external
                .upsert(entry("sick", &["review"], &[]))
                .expect("add")
        );
        // Unknown health + unknown latency: id order decides.
        assert_eq!(
            external.route("review").map(|e| e.agent_id.as_str()),
            Some("fast")
        );
        external
            .get_mut("slow")
            .expect("slow")
            .record_probe(true, Some(900), 100);
        external
            .get_mut("fast")
            .expect("fast")
            .record_probe(true, Some(100), 100);
        for tick in 0..3 {
            external
                .get_mut("sick")
                .expect("sick")
                .record_probe(false, None, 100 + tick);
        }
        assert_eq!(
            external.get("sick").expect("sick").health,
            AgentHealth::Unhealthy
        );
        let routed: Vec<&str> = external
            .route_all("REVIEW")
            .iter()
            .map(|e| e.agent_id.as_str())
            .collect();
        assert_eq!(routed, vec!["fast", "slow"]); // unhealthy excluded
        assert_eq!(
            external.route("code").map(|e| e.agent_id.as_str()),
            Some("fast")
        );
        assert!(external.route("vision").is_none());
        // EWMA latency: (100*3 + 500) / 4 = 200.
        external
            .get_mut("fast")
            .expect("fast")
            .record_probe(true, Some(500), 200);
        assert_eq!(external.get("fast").expect("fast").latency_ms, Some(200));
        // Rediscovery refreshes identity, not the failure streak.
        assert!(
            !external
                .upsert(entry("sick", &["review"], &["new"]))
                .expect("refresh")
        );
        let sick = external.get("sick").expect("sick");
        assert_eq!(sick.consecutive_failures, 3);
        assert_eq!(sick.capability_tags, vec!["new".to_string()]);
        assert!(matches!(
            external.upsert(entry(" ", &[], &[])),
            Err(RosterError::EmptyId)
        ));
    }
    #[test]
    fn external_sync_prune_and_summary() {
        let mut external = ExternalRoster::new();
        external
            .upsert(entry("peer", &["edit"], &["code"]))
            .expect("add");
        external
            .get_mut("peer")
            .expect("peer")
            .record_probe(true, Some(42), 1_000);
        let mut roster = Roster::new();
        roster
            .add(AgentNode::new("root", "Root", AgentRole::Root))
            .expect("root");
        assert_eq!(
            external
                .sync_into_roster(&mut roster, Some("root"))
                .expect("sync"),
            1
        );
        assert_eq!(
            external
                .sync_into_roster(&mut roster, Some("root"))
                .expect("resync"),
            0
        );
        let node = roster.get("peer").expect("peer node");
        assert_eq!(node.parent.as_deref(), Some("root"));
        assert_eq!(node.permissions, vec!["code".to_string()]);
        assert!(external.summary_lines()[0].contains("healthy 42ms"));
        assert_eq!(external.prune_stale(1_000 + 3_601, 3_600), 1);
        assert!(external.is_empty() && !external.remove("peer"));
    }
}

// ---------------------------------------------------------------------
// UE-393: live agent registration + heartbeat
// ---------------------------------------------------------------------
/// One live (currently reachable) agent: identity and role from its
/// [`AgentNode`], plus liveness the static roster never had —
/// registration time, last heartbeat, heartbeat count, probed
/// health, and the budget delegation eligibility checks against.
/// Time is caller-supplied unix seconds, as everywhere here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveAgent {
    pub id: String,
    pub name: String,
    pub role: AgentRole,
    pub endpoint: String,
    pub status: AgentStatus,
    pub health: AgentHealth,
    pub budget: AgentBudget,
    pub registered_unix: i64,
    pub last_heartbeat_unix: i64,
    pub heartbeat_count: u64,
}
impl LiveAgent {
    pub fn heartbeat_age_secs(&self, now_unix: i64) -> i64 {
        now_unix.saturating_sub(self.last_heartbeat_unix)
    }
    pub fn is_stale(&self, now_unix: i64, stale_after_secs: i64) -> bool {
        stale_after_secs > 0 && self.heartbeat_age_secs(now_unix) > stale_after_secs
    }
    pub fn summary_line(&self, now_unix: i64, stale_after_secs: i64) -> String {
        format!(
            "{} [{}] {} health={} heartbeat {}s ago x{}{} budget {} {}% ({})",
            self.name,
            self.role.title(),
            self.status.title(),
            self.health.title(),
            self.heartbeat_age_secs(now_unix),
            self.heartbeat_count,
            if self.is_stale(now_unix, stale_after_secs) {
                " STALE"
            } else {
                ""
            },
            self.budget.bar(),
            (self.budget.fraction() * 100.0).round() as u64,
            self.id,
        )
    }
}

/// Why one agent may or may not receive a delegation right now.
/// Every blocker is named, so the delegator (or Michael) sees the
/// exact gate instead of a bare "no".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationEligibility {
    pub agent_id: String,
    pub eligible: bool,
    pub blockers: Vec<String>,
}
impl DelegationEligibility {
    pub fn line(&self) -> String {
        if self.eligible {
            format!("{}: eligible for delegation", self.agent_id)
        } else {
            format!(
                "{}: NOT eligible — {}",
                self.agent_id,
                self.blockers.join("; ")
            )
        }
    }
}

/// Roster-wide liveness snapshot for both surfaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterHealthReport {
    pub total: usize,
    pub healthy: usize,
    pub degraded: usize,
    pub unknown: usize,
    pub unhealthy: usize,
    pub stale: usize,
    pub lines: Vec<String>,
}
impl RosterHealthReport {
    pub fn summary_line(&self) -> String {
        format!(
            "live roster: {} agent(s) — {} healthy, {} degraded, {} unknown, {} unhealthy, {} stale",
            self.total, self.healthy, self.degraded, self.unknown, self.unhealthy, self.stale
        )
    }
}

/// Registry of live agents with heartbeat expiry and delegation
/// eligibility by role + health + budget. Registration is an upsert:
/// a re-announcing agent refreshes identity/endpoint and heartbeat
/// but keeps its budget ledger and heartbeat count, so it cannot
/// launder spent budget or a failure history by re-registering.
/// `stale_after_secs <= 0` disables expiry (agents never go stale).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveRoster {
    pub agents: Vec<LiveAgent>,
    pub stale_after_secs: i64,
}
impl LiveRoster {
    pub fn new(stale_after_secs: i64) -> Self {
        LiveRoster {
            agents: Vec::new(),
            stale_after_secs,
        }
    }
    pub fn len(&self) -> usize {
        self.agents.len()
    }
    pub fn is_empty(&self) -> bool {
        self.agents.is_empty()
    }
    pub fn get(&self, id: &str) -> Option<&LiveAgent> {
        self.agents.iter().find(|a| a.id == id)
    }
    fn get_mut(&mut self, id: &str) -> Option<&mut LiveAgent> {
        self.agents.iter_mut().find(|a| a.id == id)
    }
    /// Register (or re-register) an agent as live at `now_unix`.
    /// Returns `true` when newly added. A terminal status from a
    /// previous incarnation resets to `Idle` on re-registration —
    /// the agent is demonstrably back — but budget is preserved.
    pub fn register(
        &mut self,
        node: AgentNode,
        endpoint: impl Into<String>,
        now_unix: i64,
    ) -> Result<bool, RosterError> {
        if node.id.trim().is_empty() {
            return Err(RosterError::EmptyId);
        }
        if let Some(existing) = self.get_mut(&node.id) {
            existing.name = node.name;
            existing.role = node.role;
            existing.endpoint = endpoint.into();
            if existing.status.is_terminal() {
                existing.status = AgentStatus::Idle;
            }
            existing.last_heartbeat_unix = existing.last_heartbeat_unix.max(now_unix);
            existing.heartbeat_count = existing.heartbeat_count.saturating_add(1);
            if existing.health == AgentHealth::Unknown {
                existing.health = AgentHealth::Healthy;
            }
            return Ok(false);
        }
        self.agents.push(LiveAgent {
            id: node.id,
            name: node.name,
            role: node.role,
            endpoint: endpoint.into(),
            status: node.status,
            health: AgentHealth::Healthy,
            budget: node.budget,
            registered_unix: now_unix,
            last_heartbeat_unix: now_unix,
            heartbeat_count: 1,
        });
        Ok(true)
    }
    /// Record a heartbeat with the agent's self-reported health.
    /// Out-of-order heartbeats (older than the last one seen) are
    /// ignored and return `false` — a delayed packet must not
    /// rewind liveness or resurrect a stale verdict.
    pub fn heartbeat(
        &mut self,
        id: &str,
        health: AgentHealth,
        now_unix: i64,
    ) -> Result<bool, RosterError> {
        let agent = self
            .get_mut(id)
            .ok_or_else(|| RosterError::UnknownAgent(id.to_string()))?;
        if now_unix < agent.last_heartbeat_unix {
            return Ok(false);
        }
        agent.last_heartbeat_unix = now_unix;
        agent.health = health;
        agent.heartbeat_count = agent.heartbeat_count.saturating_add(1);
        Ok(true)
    }
    pub fn set_status(&mut self, id: &str, status: AgentStatus) -> Result<(), RosterError> {
        match self.get_mut(id) {
            Some(agent) => {
                agent.status = status;
                Ok(())
            }
            None => Err(RosterError::UnknownAgent(id.to_string())),
        }
    }
    /// Charge usage against a live agent's budget (saturating).
    pub fn record_usage(
        &mut self,
        id: &str,
        tokens: u64,
        cost_cents: u64,
    ) -> Result<(), RosterError> {
        match self.get_mut(id) {
            Some(agent) => {
                agent.budget.record(tokens, cost_cents);
                Ok(())
            }
            None => Err(RosterError::UnknownAgent(id.to_string())),
        }
    }
    /// Remove every agent whose heartbeat is older than the stale
    /// threshold; returns the expired ids in registration order.
    /// Expiry is removal from the *live* registry only — the static
    /// delegation [`Roster`] keeps the historical node.
    pub fn expire_stale(&mut self, now_unix: i64) -> Vec<String> {
        if self.stale_after_secs <= 0 {
            return Vec::new();
        }
        let stale_after = self.stale_after_secs;
        let expired: Vec<String> = self
            .agents
            .iter()
            .filter(|a| a.is_stale(now_unix, stale_after))
            .map(|a| a.id.clone())
            .collect();
        self.agents.retain(|a| !a.is_stale(now_unix, stale_after));
        expired
    }
    /// Delegation eligibility for one agent: role must match (when
    /// `role` is given), heartbeat must be fresh, health must be
    /// routable, status must not be terminal/blocked, and the
    /// remaining budget must cover the delegation's estimated cost
    /// (uncapped dimensions always cover).
    pub fn eligibility(
        &self,
        id: &str,
        role: Option<AgentRole>,
        need_tokens: u64,
        need_cost_cents: u64,
        now_unix: i64,
    ) -> DelegationEligibility {
        let mut blockers: Vec<String> = Vec::new();
        match self.get(id) {
            None => blockers.push("not registered live".to_string()),
            Some(agent) => {
                if let Some(wanted) = role {
                    if agent.role != wanted {
                        blockers.push(format!(
                            "role is {}, delegation needs {}",
                            agent.role.title(),
                            wanted.title()
                        ));
                    }
                }
                if agent.is_stale(now_unix, self.stale_after_secs) {
                    blockers.push(format!(
                        "heartbeat stale ({}s old, limit {}s)",
                        agent.heartbeat_age_secs(now_unix),
                        self.stale_after_secs
                    ));
                }
                if !agent.health.is_routable() {
                    blockers.push(format!("health is {}", agent.health.title()));
                }
                match &agent.status {
                    AgentStatus::Blocked(reason) => blockers.push(format!("blocked: {reason}")),
                    AgentStatus::Done => blockers.push("already done".to_string()),
                    AgentStatus::Failed(reason) => blockers.push(format!("failed: {reason}")),
                    AgentStatus::Idle | AgentStatus::Working => {}
                }
                if agent.budget.over_budget() {
                    blockers.push("already over budget".to_string());
                }
                if let Some(remaining) = agent.budget.remaining_tokens() {
                    if remaining < need_tokens {
                        blockers.push(format!(
                            "token budget: {remaining} remaining, delegation needs {need_tokens}"
                        ));
                    }
                }
                if let Some(remaining) = agent.budget.remaining_cost_cents() {
                    if remaining < need_cost_cents {
                        blockers.push(format!(
                            "cost budget: {remaining}c remaining, delegation needs {need_cost_cents}c"
                        ));
                    }
                }
            }
        }
        DelegationEligibility {
            agent_id: id.to_string(),
            eligible: blockers.is_empty(),
            blockers,
        }
    }
    /// Ids of every currently eligible agent for a delegation,
    /// best first: health rank, then least budget consumed, then id.
    pub fn eligible_agents(
        &self,
        role: Option<AgentRole>,
        need_tokens: u64,
        need_cost_cents: u64,
        now_unix: i64,
    ) -> Vec<String> {
        let mut eligible: Vec<&LiveAgent> = self
            .agents
            .iter()
            .filter(|a| {
                self.eligibility(&a.id, role, need_tokens, need_cost_cents, now_unix)
                    .eligible
            })
            .collect();
        eligible.sort_by(|a, b| {
            a.health
                .rank()
                .cmp(&b.health.rank())
                .then_with(|| {
                    a.budget
                        .fraction()
                        .partial_cmp(&b.budget.fraction())
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| a.id.cmp(&b.id))
        });
        eligible.into_iter().map(|a| a.id.clone()).collect()
    }
    /// Health snapshot: counts by health, stale count, and one line
    /// per agent (registration order) for both surfaces.
    pub fn health_report(&self, now_unix: i64) -> RosterHealthReport {
        let count = |health: AgentHealth| self.agents.iter().filter(|a| a.health == health).count();
        let mut report = RosterHealthReport {
            total: self.agents.len(),
            healthy: count(AgentHealth::Healthy),
            degraded: count(AgentHealth::Degraded),
            unknown: count(AgentHealth::Unknown),
            unhealthy: count(AgentHealth::Unhealthy),
            stale: self
                .agents
                .iter()
                .filter(|a| a.is_stale(now_unix, self.stale_after_secs))
                .count(),
            lines: Vec::new(),
        };
        report.lines.push(report.summary_line());
        if self.agents.is_empty() {
            report
                .lines
                .push("  (no live agents registered)".to_string());
        } else {
            report.lines.extend(
                self.agents
                    .iter()
                    .map(|a| format!("  {}", a.summary_line(now_unix, self.stale_after_secs))),
            );
        }
        report
    }
}

#[cfg(test)]
mod ue393_tests {
    use super::*;

    fn coder(id: &str, max_tokens: u64) -> AgentNode {
        AgentNode::new(id, id, AgentRole::Coder).with_budget(AgentBudget::new(max_tokens, 1_000))
    }

    #[test]
    fn register_heartbeat_expire_lifecycle() {
        let mut live = LiveRoster::new(60);
        assert!(
            live.register(coder("coder-1", 10_000), "local", 1_000)
                .unwrap()
        );
        assert!(
            live.register(
                AgentNode::new("rev-1", "rev-1", AgentRole::Reviewer),
                "https://peer.example",
                1_000
            )
            .unwrap()
        );
        // Re-registration refreshes, preserves budget ledger.
        live.record_usage("coder-1", 4_000, 100).unwrap();
        assert!(
            !live
                .register(coder("coder-1", 10_000), "local", 1_030)
                .unwrap()
        );
        assert_eq!(live.get("coder-1").unwrap().budget.used_tokens, 4_000);
        // Heartbeat keeps rev-1 fresh; coder-1 goes stale and expires.
        assert!(
            live.heartbeat("rev-1", AgentHealth::Healthy, 1_090)
                .unwrap()
        );
        // Out-of-order heartbeat is ignored.
        assert!(
            !live
                .heartbeat("rev-1", AgentHealth::Unhealthy, 1_050)
                .unwrap()
        );
        assert_eq!(live.get("rev-1").unwrap().health, AgentHealth::Healthy);
        let expired = live.expire_stale(1_100);
        assert_eq!(expired, vec!["coder-1".to_string()]);
        assert_eq!(live.len(), 1);
        assert!(
            live.heartbeat("ghost", AgentHealth::Healthy, 1_100)
                .is_err()
        );
        let report = live.health_report(1_100);
        assert_eq!((report.total, report.healthy, report.stale), (1, 1, 0));
        assert!(report.lines[0].contains("1 healthy"));
    }

    #[test]
    fn eligibility_checks_role_health_staleness_and_budget() {
        let mut live = LiveRoster::new(60);
        live.register(coder("coder-1", 10_000), "local", 1_000)
            .unwrap();
        live.register(coder("coder-2", 1_000), "local", 1_000)
            .unwrap();
        live.record_usage("coder-2", 900, 0).unwrap();
        // coder-1 can cover 5k tokens; coder-2 has only 100 left.
        let ok = live.eligibility("coder-1", Some(AgentRole::Coder), 5_000, 0, 1_010);
        assert!(ok.eligible, "{}", ok.line());
        let poor = live.eligibility("coder-2", Some(AgentRole::Coder), 5_000, 0, 1_010);
        assert!(!poor.eligible);
        assert!(poor.line().contains("token budget"));
        // Wrong role and stale heartbeat both named.
        let wrong = live.eligibility("coder-1", Some(AgentRole::Reviewer), 0, 0, 1_010);
        assert!(wrong.line().contains("role is Coder"));
        let stale = live.eligibility("coder-1", None, 0, 0, 2_000);
        assert!(stale.line().contains("heartbeat stale"));
        // Unhealthy is never routable.
        live.heartbeat("coder-1", AgentHealth::Unhealthy, 1_020)
            .unwrap();
        assert!(!live.eligibility("coder-1", None, 0, 0, 1_030).eligible);
        assert_eq!(
            live.eligible_agents(Some(AgentRole::Coder), 50, 0, 1_030),
            vec!["coder-2".to_string()]
        );
        assert!(!live.eligibility("ghost", None, 0, 0, 1_030).eligible);
    }
}
