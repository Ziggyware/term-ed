//! Task lifecycle state and task records.
#[allow(unused_imports)]
use super::*;

// ---------------------------------------------------------------------
// Task lifecycle
// ---------------------------------------------------------------------
/// A2A task state. Terminal states accept no further transitions
/// (re-delivery of the same terminal state is idempotent).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TaskState {
    #[default]
    Submitted,
    Working,
    InputRequired,
    Completed,
    Failed,
    Canceled,
    Rejected,
    AuthRequired,
    Unknown,
}
impl TaskState {
    pub fn wire(self) -> &'static str {
        match self {
            TaskState::Submitted => "submitted",
            TaskState::Working => "working",
            TaskState::InputRequired => "input-required",
            TaskState::Completed => "completed",
            TaskState::Failed => "failed",
            TaskState::Canceled => "canceled",
            TaskState::Rejected => "rejected",
            TaskState::AuthRequired => "auth-required",
            TaskState::Unknown => "unknown",
        }
    }
    pub fn from_wire(wire: &str) -> TaskState {
        match wire.trim().to_ascii_lowercase().as_str() {
            "submitted" => TaskState::Submitted,
            "working" => TaskState::Working,
            "input-required" | "input_required" => TaskState::InputRequired,
            "completed" | "complete" | "done" => TaskState::Completed,
            "failed" | "failure" | "error" => TaskState::Failed,
            "canceled" | "cancelled" => TaskState::Canceled,
            "rejected" => TaskState::Rejected,
            "auth-required" | "auth_required" => TaskState::AuthRequired,
            _ => TaskState::Unknown,
        }
    }
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            TaskState::Completed | TaskState::Failed | TaskState::Canceled | TaskState::Rejected
        )
    }
    pub fn needs_input(self) -> bool {
        matches!(self, TaskState::InputRequired | TaskState::AuthRequired)
    }
    /// Legal forward transitions. Same-state is always allowed so
    /// duplicate status delivery dedupes instead of erroring.
    pub fn can_transition_to(self, next: TaskState) -> bool {
        if self == next {
            return true;
        }
        match self {
            TaskState::Submitted => matches!(
                next,
                TaskState::Working
                    | TaskState::InputRequired
                    | TaskState::AuthRequired
                    | TaskState::Completed
                    | TaskState::Failed
                    | TaskState::Canceled
                    | TaskState::Rejected
            ),
            TaskState::Working => matches!(
                next,
                TaskState::InputRequired
                    | TaskState::AuthRequired
                    | TaskState::Completed
                    | TaskState::Failed
                    | TaskState::Canceled
            ),
            TaskState::InputRequired | TaskState::AuthRequired => matches!(
                next,
                TaskState::Working | TaskState::Completed | TaskState::Failed | TaskState::Canceled
            ),
            TaskState::Unknown => true,
            _ => false,
        }
    }
}
/// Metered consumption charged against a delegation contract.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub tokens: u64,
    pub cost_cents: u64,
    pub tool_calls: u64,
}
impl Usage {
    pub fn add(&mut self, other: Usage) {
        self.tokens = self.tokens.saturating_add(other.tokens);
        self.cost_cents = self.cost_cents.saturating_add(other.cost_cents);
        self.tool_calls = self.tool_calls.saturating_add(other.tool_calls);
    }
    pub(super) fn to_json(self) -> Value {
        json!({ "tokens": self.tokens, "costCents": self.cost_cents, "toolCalls": self.tool_calls })
    }
    pub(super) fn from_json(value: &Value) -> Usage {
        let obj = value.as_object();
        let get = |key: &str| {
            obj.and_then(|o| o.get(key))
                .and_then(Value::as_u64)
                .unwrap_or(0)
        };
        Usage {
            tokens: get("tokens"),
            cost_cents: get("costCents"),
            tool_calls: get("toolCalls"),
        }
    }
}
/// One A2A task as tracked by client or server.
#[derive(Debug, Clone, PartialEq)]
pub struct A2aTask {
    pub id: String,
    pub context_id: String,
    pub state: TaskState,
    pub status_message: Option<A2aMessage>,
    pub artifacts: Vec<Artifact>,
    pub history: Vec<A2aMessage>,
    pub metadata: Map<String, Value>,
    pub parent_task_id: Option<String>,
    pub usage: Usage,
    pub updated_unix: i64,
}
impl A2aTask {
    pub fn new(id: impl Into<String>, context_id: impl Into<String>, now_unix: i64) -> Self {
        A2aTask {
            id: id.into(),
            context_id: context_id.into(),
            state: TaskState::Submitted,
            status_message: None,
            artifacts: Vec::new(),
            history: Vec::new(),
            metadata: Map::new(),
            parent_task_id: None,
            usage: Usage::default(),
            updated_unix: now_unix,
        }
    }
    pub fn is_terminal(&self) -> bool {
        self.state.is_terminal()
    }
    /// Apply a status transition, enforcing the state machine.
    /// Duplicate delivery of the current state is a no-op success.
    pub fn transition(
        &mut self,
        next: TaskState,
        message: Option<A2aMessage>,
        now_unix: i64,
    ) -> Result<bool, A2aError> {
        if !self.state.can_transition_to(next) {
            return Err(A2aError::InvalidTransition {
                task_id: self.id.clone(),
                from: self.state.wire().to_string(),
                to: next.wire().to_string(),
            });
        }
        let changed = self.state != next;
        self.state = next;
        if message.is_some() {
            self.status_message = message;
        }
        self.updated_unix = now_unix;
        Ok(changed)
    }
    /// Add an artifact, deduping by artifact id (duplicate delivery
    /// replaces nothing and reports false). With `append`, parts of
    /// an existing artifact grow instead (streaming chunks).
    pub fn upsert_artifact(&mut self, artifact: Artifact, append: bool) -> bool {
        if let Some(existing) = self
            .artifacts
            .iter_mut()
            .find(|a| a.artifact_id == artifact.artifact_id && !artifact.artifact_id.is_empty())
        {
            if append {
                existing.parts.extend(artifact.parts);
                existing.provenance = artifact.provenance.or(existing.provenance.take());
                return true;
            }
            return false;
        }
        self.artifacts.push(artifact);
        true
    }
    pub fn failure_reason(&self) -> Option<String> {
        if self.state == TaskState::Failed || self.state == TaskState::Rejected {
            self.status_message
                .as_ref()
                .map(|m| m.text_content())
                .filter(|text| !text.is_empty())
        } else {
            None
        }
    }
    pub fn summary_line(&self) -> String {
        format!(
            "task {} [{}] context {} artifacts={} tokens={} cost={}c tools={}",
            self.id,
            self.state.wire(),
            self.context_id,
            self.artifacts.len(),
            self.usage.tokens,
            self.usage.cost_cents,
            self.usage.tool_calls,
        )
    }
    pub(super) fn from_json(value: &Value) -> Result<A2aTask, A2aError> {
        let obj = value
            .as_object()
            .ok_or_else(|| A2aError::Protocol("task is not a JSON object".into()))?;
        let id = str_field(obj, "id").unwrap_or_default().to_string();
        if id.is_empty() {
            return Err(A2aError::Protocol("task has no id".into()));
        }
        let status = obj.get("status").and_then(Value::as_object);
        let state = status
            .and_then(|s| str_field(s, "state"))
            .map(TaskState::from_wire)
            .unwrap_or_default();
        let status_message = status
            .and_then(|s| s.get("message"))
            .and_then(A2aMessage::from_json);
        let metadata = obj
            .get("metadata")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let usage = metadata
            .get("term-ed/usage")
            .map(Usage::from_json)
            .unwrap_or_default();
        let parent_task_id = metadata
            .get(DELEGATION_METADATA_KEY)
            .and_then(|d| d.get("parentTaskId"))
            .and_then(Value::as_str)
            .map(str::to_string);
        Ok(A2aTask {
            id,
            context_id: str_field(obj, "contextId").unwrap_or_default().to_string(),
            state,
            status_message,
            artifacts: obj
                .get("artifacts")
                .and_then(Value::as_array)
                .map(|items| items.iter().filter_map(Artifact::from_json).collect())
                .unwrap_or_default(),
            history: obj
                .get("history")
                .and_then(Value::as_array)
                .map(|items| items.iter().filter_map(A2aMessage::from_json).collect())
                .unwrap_or_default(),
            metadata,
            parent_task_id,
            usage,
            updated_unix: 0,
        })
    }
    pub(super) fn to_json(&self) -> Value {
        let mut metadata = self.metadata.clone();
        metadata.insert("term-ed/usage".into(), self.usage.to_json());
        let mut status = Map::new();
        status.insert("state".into(), json!(self.state.wire()));
        if let Some(message) = &self.status_message {
            status.insert("message".into(), message.to_json());
        }
        json!({
            "kind": "task",
            "id": self.id,
            "contextId": self.context_id,
            "status": Value::Object(status),
            "artifacts": self.artifacts.iter().map(Artifact::to_json).collect::<Vec<_>>(),
            "history": self.history.iter().map(A2aMessage::to_json).collect::<Vec<_>>(),
            "metadata": Value::Object(metadata),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn task_state_machine_and_artifact_dedupe() {
        assert!(TaskState::Submitted.can_transition_to(TaskState::Working));
        assert!(TaskState::Working.can_transition_to(TaskState::InputRequired));
        assert!(TaskState::InputRequired.can_transition_to(TaskState::Working));
        assert!(!TaskState::Completed.can_transition_to(TaskState::Working));
        assert!(TaskState::Completed.can_transition_to(TaskState::Completed));
        assert_eq!(TaskState::from_wire("cancelled"), TaskState::Canceled);
        let mut task = A2aTask::new("t1", "ctx", 100);
        assert!(
            task.transition(TaskState::Working, None, 101)
                .expect("working")
        );
        assert!(
            !task
                .transition(TaskState::Working, None, 102)
                .expect("dupe")
        );
        let artifact =
            Artifact::text("a1", "out", "hello").stamp_provenance("peer", "t1", "c1", 103, "test");
        assert!(artifact.provenance_intact());
        assert!(task.upsert_artifact(artifact.clone(), false));
        assert!(!task.upsert_artifact(artifact.clone(), false)); // duplicate delivery
        assert!(task.upsert_artifact(Artifact::text("a1", "out", " world"), true));
        assert_eq!(task.artifacts.len(), 1);
        assert_eq!(task.artifacts[0].text_content(), "hello\n world");
        task.transition(TaskState::Completed, None, 104)
            .expect("complete");
        assert!(matches!(
            task.transition(TaskState::Working, None, 105),
            Err(A2aError::InvalidTransition { .. })
        ));
        let parsed = A2aTask::from_json(&task.to_json()).expect("task round-trip");
        assert_eq!(parsed.state, TaskState::Completed);
        assert_eq!(parsed.artifacts.len(), 1);
    }
}
