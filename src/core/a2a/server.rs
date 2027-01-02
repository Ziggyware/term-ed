//! Transport-agnostic A2A server handler core.
#[allow(unused_imports)]
use super::*;

// ---------------------------------------------------------------------
// Server handler core (pure functions over JSON values)
// ---------------------------------------------------------------------
/// What a handler receives for one accepted delegation.
#[derive(Debug, Clone)]
pub struct ServerTaskRequest {
    pub task_id: String,
    pub context_id: String,
    pub message: A2aMessage,
    pub contract: Option<DelegationContract>,
}
/// What a handler returns. Usage is metered against the contract;
/// over-budget completion becomes a terminal budget failure.
#[derive(Debug, Clone)]
pub enum ServerOutcome {
    Completed {
        artifacts: Vec<Artifact>,
        message: Option<String>,
        usage: Usage,
    },
    InputRequired {
        message: String,
        usage: Usage,
    },
    AuthRequired {
        message: String,
    },
    Failed {
        reason: String,
        usage: Usage,
    },
    Working {
        message: Option<String>,
        usage: Usage,
    },
}
/// The work itself, supplied by the surface (builtin agent, a
/// scripted peer in tests, ...). The protocol core owns lifecycle,
/// dedupe, contract enforcement and cancellation around it.
pub trait TaskHandler: Send {
    fn handle(&mut self, request: &ServerTaskRequest, now_unix: i64) -> ServerOutcome;
}
/// Handler that echoes the request text as one artifact; useful as
/// a smoke peer and as the default until a surface wires real work.
#[derive(Debug, Default)]
pub struct EchoHandler;
impl TaskHandler for EchoHandler {
    fn handle(&mut self, request: &ServerTaskRequest, _now_unix: i64) -> ServerOutcome {
        ServerOutcome::Completed {
            artifacts: vec![Artifact::text(
                make_id("artifact", &request.task_id, 0),
                "echo",
                request.message.text_content(),
            )],
            message: Some("echoed".into()),
            usage: Usage {
                tokens: 1,
                cost_cents: 0,
                tool_calls: 0,
            },
        }
    }
}
/// One delegated task handed to the registered agent executor.
/// `max_tokens` is the contract cap (0 = uncapped); the executor
/// must not run tools on a peer's behalf — it answers with text.
#[derive(Debug, Clone)]
pub struct AgentTask {
    pub task_id: String,
    pub context_id: String,
    pub text: String,
    pub max_tokens: u64,
    pub deadline_unix: Option<i64>,
}
/// What the agent executor returns: answer text + metered usage.
#[derive(Debug, Clone)]
pub struct AgentAnswer {
    pub text: String,
    pub usage: Usage,
}
pub type AgentExecutor =
    std::sync::Arc<dyn Fn(&AgentTask) -> Result<AgentAnswer, String> + Send + Sync>;

fn agent_executor_slot(
) -> &'static std::sync::Mutex<Option<AgentExecutor>> {
    static SLOT: std::sync::OnceLock<std::sync::Mutex<Option<AgentExecutor>>> =
        std::sync::OnceLock::new();
    SLOT.get_or_init(|| std::sync::Mutex::new(None))
}
/// Register (or replace) the process-wide agent executor the A2A
/// listener routes delegated tasks to. builtin_agent installs its
/// configured provider here; `None` clears it (tasks then fail
/// honestly as auth-required, never echo).
pub fn register_agent_executor(executor: Option<AgentExecutor>) {
    if let Ok(mut slot) = agent_executor_slot().lock() {
        *slot = executor;
    }
}
pub fn agent_executor_registered() -> bool {
    agent_executor_slot()
        .lock()
        .map(|slot| slot.is_some())
        .unwrap_or(false)
}

/// Handler routing delegated tasks to the registered agent
/// executor (round 42; replaces the echo smoke peer in the app).
/// No executor, an expired contract deadline, or an empty request
/// each produce a named honest state — never a fabricated answer.
#[derive(Debug, Default)]
pub struct AgentRoutedHandler;
impl TaskHandler for AgentRoutedHandler {
    fn handle(&mut self, request: &ServerTaskRequest, now_unix: i64) -> ServerOutcome {
        let text = request.message.text_content();
        if text.trim().is_empty() {
            return ServerOutcome::InputRequired {
                message: "delegated task carried no text".into(),
                usage: Usage::default(),
            };
        }
        let contract = request.contract.as_ref();
        if let Some(deadline) = contract.and_then(|c| c.deadline_unix)
            && now_unix > deadline
        {
            return ServerOutcome::Failed {
                reason: "delegation contract deadline already passed".into(),
                usage: Usage::default(),
            };
        }
        let executor = agent_executor_slot()
            .lock()
            .ok()
            .and_then(|slot| slot.clone());
        let Some(executor) = executor else {
            return ServerOutcome::AuthRequired {
                message: "agent executor not registered: start the built-in                           agent (provider configured) before delegating"
                    .into(),
            };
        };
        let task = AgentTask {
            task_id: request.task_id.clone(),
            context_id: request.context_id.clone(),
            text,
            max_tokens: contract.map(|c| c.max_tokens).unwrap_or(0),
            deadline_unix: contract.and_then(|c| c.deadline_unix),
        };
        match executor(&task) {
            Ok(answer) => ServerOutcome::Completed {
                artifacts: vec![Artifact::text(
                    make_id("artifact", &request.task_id, 0),
                    "agent-answer",
                    answer.text,
                )],
                message: Some(
                    "answered by term-ed built-in agent provider (no tools run)"
                        .into(),
                ),
                usage: answer.usage,
            },
            Err(e) => ServerOutcome::Failed {
                reason: format!("agent executor: {e}"),
                usage: Usage::default(),
            },
        }
    }
}

/// A2A server state: card, tasks, idempotency index, parent/child
/// links. Mount via [`A2aServer::handle_http`] on any transport;
/// no socket listener lives here (honest partial, by design).
pub struct A2aServer {
    pub(super) card: AgentCard,
    pub(super) handler: Box<dyn TaskHandler>,
    pub(super) tasks: HashMap<String, A2aTask>,
    pub(super) task_by_idempotency: HashMap<String, String>,
    pub(super) children: HashMap<String, Vec<String>>,
    pub(super) counter: u64,
    /// Peer-registered push webhooks per task id.
    pub(super) push_configs: HashMap<String, PushNotificationConfig>,
    /// Whether push delivery is enabled (settings); default on.
    pub push_enabled: bool,
    /// Last push delivery outcomes (value-free), newest last.
    /// Shared with delivery threads so outcomes are really recorded.
    pub push_log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}
impl A2aServer {
    pub fn new(card: AgentCard, handler: Box<dyn TaskHandler>) -> Self {
        A2aServer {
            card,
            handler,
            tasks: HashMap::new(),
            task_by_idempotency: HashMap::new(),
            children: HashMap::new(),
            counter: 0,
            push_configs: HashMap::new(),
            push_enabled: true,
            push_log: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }
    pub fn card(&self) -> &AgentCard {
        &self.card
    }
    pub fn task(&self, task_id: &str) -> Option<&A2aTask> {
        self.tasks.get(task_id)
    }
    pub fn task_count(&self) -> usize {
        self.tasks.len()
    }
    /// HTTP routing for a transport to mount: card discovery and
    /// JSON-RPC POST. Returns (status, JSON body).
    pub fn handle_http(
        &mut self,
        method: &str,
        path: &str,
        body: &str,
        now_unix: i64,
    ) -> (u16, Value) {
        let path = path.split('?').next().unwrap_or(path);
        match (method.to_ascii_uppercase().as_str(), path) {
            ("GET", AGENT_CARD_PATH) | ("GET", LEGACY_AGENT_CARD_PATH) => {
                (200, self.card.to_json())
            }
            ("POST", "/") | ("POST", "/a2a") => {
                let parsed: Result<Value, _> = serde_json::from_str(body);
                match parsed {
                    Ok(request) => (200, self.handle_jsonrpc(&request, now_unix)),
                    Err(error) => (
                        200,
                        rpc_error(Value::Null, ERR_PARSE, &format!("parse error: {error}")),
                    ),
                }
            }
            _ => (
                404,
                json!({ "error": format!("no A2A route for {method} {path}") }),
            ),
        }
    }
    /// One JSON-RPC request -> one JSON-RPC response value.
    pub fn handle_jsonrpc(&mut self, request: &Value, now_unix: i64) -> Value {
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let Some(method) = request.get("method").and_then(Value::as_str) else {
            return rpc_error(id, ERR_INVALID_REQUEST, "missing method");
        };
        let params = request.get("params").cloned().unwrap_or(Value::Null);
        match method {
            "message/send" => self.handle_message_send(id, &params, now_unix),
            "message/stream" => {
                // Without a streaming transport this answers with the
                // final task as a single result; SSE framing is the
                // transport's job (see stream_events_for).
                self.handle_message_send(id, &params, now_unix)
            }
            "tasks/pushNotificationConfig/set" => {
                self.handle_push_config_set(id, &params)
            }
            "tasks/pushNotificationConfig/get" => {
                self.handle_push_config_get(id, &params)
            }
            "tasks/get" => self.handle_tasks_get(id, &params),
            "tasks/cancel" => self.handle_tasks_cancel(id, &params, now_unix),
            "agent/getAuthenticatedExtendedCard" => {
                if self.card.supports_authenticated_extended_card {
                    rpc_result(id, self.card.to_json())
                } else {
                    rpc_error(
                        id,
                        ERR_UNSUPPORTED_OPERATION,
                        "authenticated extended card not configured",
                    )
                }
            }
            other => rpc_error(
                id,
                ERR_METHOD_NOT_FOUND,
                &format!("unknown A2A method {other:?}"),
            ),
        }
    }
    pub(super) fn handle_message_send(&mut self, id: Value, params: &Value, now_unix: i64) -> Value {
        let Some(message_value) = params.get("message") else {
            return rpc_error(id, ERR_INVALID_PARAMS, "params.message is required");
        };
        let Some(message) = A2aMessage::from_json(message_value) else {
            return rpc_error(id, ERR_INVALID_PARAMS, "params.message is malformed");
        };
        // Schema version: params-level protocolVersion, when sent.
        if let Some(found) = params.get("protocolVersion").and_then(Value::as_str) {
            let major = |v: &str| {
                v.trim()
                    .trim_start_matches('v')
                    .split('.')
                    .next()
                    .unwrap_or("")
                    .to_string()
            };
            if !found.trim().is_empty() && major(found) != major(PROTOCOL_VERSION) {
                return rpc_error(
                    id,
                    ERR_SCHEMA_VERSION_MISMATCH,
                    &format!("peer speaks {found}, this agent speaks {PROTOCOL_VERSION}"),
                );
            }
        }
        let contract = match DelegationContract::extract_from(&message) {
            Ok(contract) => contract,
            Err(A2aError::SchemaVersionMismatch { found, .. }) => {
                return rpc_error(
                    id,
                    ERR_SCHEMA_VERSION_MISMATCH,
                    &format!(
                        "delegation metadata speaks {found}, this agent speaks {PROTOCOL_VERSION}"
                    ),
                );
            }
            Err(error) => return rpc_error(id, ERR_INVALID_PARAMS, &error.to_string()),
        };
        // Duplicate delivery dedupe: same idempotency key returns
        // the existing task, handler never runs twice.
        if let Some(contract) = &contract {
            if let Some(existing_id) = self.task_by_idempotency.get(&contract.idempotency_key) {
                if let Some(existing) = self.tasks.get(existing_id) {
                    return rpc_result(id, existing.to_json());
                }
            }
            if let Err(error) = contract.validate(now_unix) {
                return rpc_error(id, ERR_CONTRACT_VIOLATION, &error.to_string());
            }
        }
        self.counter += 1;
        let seed = contract
            .as_ref()
            .map(|c| c.idempotency_key.clone())
            .unwrap_or_else(|| message.message_id.clone());
        let task_id = make_id("task", &seed, self.counter);
        let context_id = message
            .context_id
            .clone()
            .unwrap_or_else(|| make_id("ctx", &task_id, self.counter));
        let mut task = A2aTask::new(task_id.clone(), context_id.clone(), now_unix);
        task.history.push(message.clone());
        if let Some(contract) = &contract {
            task.parent_task_id = contract.parent_task_id.clone();
            task.metadata
                .insert(DELEGATION_METADATA_KEY.into(), contract.to_metadata());
            self.task_by_idempotency
                .insert(contract.idempotency_key.clone(), task_id.clone());
            if let Some(parent) = &contract.parent_task_id {
                let siblings = self.children.entry(parent.clone()).or_default();
                if !siblings.contains(&task_id) {
                    siblings.push(task_id.clone());
                }
            }
        }
        let _ = task.transition(TaskState::Working, None, now_unix);
        let request = ServerTaskRequest {
            task_id: task_id.clone(),
            context_id,
            message,
            contract: contract.clone(),
        };
        if let Some(cfg) = params
            .pointer("/configuration/pushNotificationConfig")
            .and_then(PushNotificationConfig::from_json)
        {
            self.push_configs.insert(task_id.clone(), cfg);
        }
        let outcome = self.handler.handle(&request, now_unix);
        self.apply_outcome(&mut task, outcome, contract.as_ref(), now_unix);
        let rendered = task.to_json();
        self.tasks.insert(task_id.clone(), task);
        self.deliver_push(&task_id);
        rpc_result(id, rendered)
    }
    pub(super) fn apply_outcome(
        &self,
        task: &mut A2aTask,
        outcome: ServerOutcome,
        contract: Option<&DelegationContract>,
        now_unix: i64,
    ) {
        let agent_id = self.card.roster_id();
        let contract_id = contract.map(|c| c.id.as_str()).unwrap_or("");
        let (state, text, usage) = match outcome {
            ServerOutcome::Completed {
                artifacts,
                message,
                usage,
            } => {
                for artifact in artifacts {
                    let stamped = if artifact.provenance.is_none() {
                        artifact.stamp_provenance(
                            &agent_id,
                            &task.id,
                            contract_id,
                            now_unix,
                            "a2a-server",
                        )
                    } else {
                        artifact
                    };
                    task.upsert_artifact(stamped, false);
                }
                (TaskState::Completed, message, usage)
            }
            ServerOutcome::InputRequired { message, usage } => {
                (TaskState::InputRequired, Some(message), usage)
            }
            ServerOutcome::AuthRequired { message } => {
                (TaskState::AuthRequired, Some(message), Usage::default())
            }
            ServerOutcome::Failed { reason, usage } => (TaskState::Failed, Some(reason), usage),
            ServerOutcome::Working { message, usage } => (TaskState::Working, message, usage),
        };
        task.usage.add(usage);
        // Budget exhaustion is a terminal failure even when the
        // handler claims completion: the contract outranks the claim.
        let mut state = state;
        let mut text = text;
        if let Some(contract) = contract {
            if let Err(error) = contract.check_usage(task.usage) {
                state = TaskState::Failed;
                text = Some(format!("budget exhausted: {error}"));
                task.metadata.insert(
                    "term-ed/failure".into(),
                    json!({ "kind": "budget-exhausted", "detail": error.to_string() }),
                );
            } else if contract.check_deadline(now_unix).is_err() && !state.is_terminal() {
                state = TaskState::Failed;
                text = Some("deadline exceeded".into());
                task.metadata.insert(
                    "term-ed/failure".into(),
                    json!({ "kind": "deadline-exceeded" }),
                );
            }
        }
        let status_message = text.map(|body| {
            let mut reply = A2aMessage::text(
                make_id("msg", &task.id, now_unix.unsigned_abs()),
                MessageRole::Agent,
                body,
            );
            reply.task_id = Some(task.id.clone());
            reply.context_id = Some(task.context_id.clone());
            reply
        });
        if task.state.can_transition_to(state) {
            let _ = task.transition(state, status_message, now_unix);
        } else {
            task.state = state;
            task.status_message = status_message;
            task.updated_unix = now_unix;
        }
    }
    pub(super) fn handle_tasks_get(&self, id: Value, params: &Value) -> Value {
        let Some(task_id) = params.get("id").and_then(Value::as_str) else {
            return rpc_error(id, ERR_INVALID_PARAMS, "params.id is required");
        };
        match self.tasks.get(task_id) {
            Some(task) => rpc_result(id, task.to_json()),
            None => rpc_error(id, ERR_TASK_NOT_FOUND, &format!("task {task_id} not found")),
        }
    }
    pub(super) fn handle_tasks_cancel(&mut self, id: Value, params: &Value, now_unix: i64) -> Value {
        let Some(task_id) = params.get("id").and_then(Value::as_str).map(str::to_string) else {
            return rpc_error(id, ERR_INVALID_PARAMS, "params.id is required");
        };
        if !self.tasks.contains_key(&task_id) {
            return rpc_error(id, ERR_TASK_NOT_FOUND, &format!("task {task_id} not found"));
        }
        // Cancellation propagates to descendants first.
        let mut order: Vec<String> = Vec::new();
        let mut stack: Vec<String> = vec![task_id.clone()];
        while let Some(current) = stack.pop() {
            if order.contains(&current) {
                continue;
            }
            order.push(current.clone());
            if let Some(kids) = self.children.get(&current) {
                stack.extend(kids.iter().cloned());
            }
        }
        order.reverse();
        for current in &order {
            if let Some(task) = self.tasks.get_mut(current) {
                if !task.is_terminal() {
                    let note = A2aMessage::text(
                        make_id("msg", current, now_unix.unsigned_abs()),
                        MessageRole::Agent,
                        if current == &task_id {
                            "canceled by delegator"
                        } else {
                            "canceled: parent task canceled"
                        },
                    );
                    if task.state.can_transition_to(TaskState::Canceled) {
                        let _ = task.transition(TaskState::Canceled, Some(note), now_unix);
                    } else {
                        task.state = TaskState::Canceled;
                        task.status_message = Some(note);
                        task.updated_unix = now_unix;
                    }
                }
            }
        }
        self.deliver_push(&task_id);
        match self.tasks.get(&task_id) {
            Some(task) => rpc_result(id, task.to_json()),
            None => rpc_error(id, ERR_TASK_NOT_FOUND, &format!("task {task_id} not found")),
        }
    }
    pub fn set_card(&mut self, card: AgentCard) {
        self.card = card;
    }
    pub fn push_log_lines(&self) -> Vec<String> {
        self.push_log
            .lock()
            .map(|entries| entries.clone())
            .unwrap_or_default()
    }
    pub fn push_config_count(&self) -> usize {
        self.push_configs.len()
    }
    /// Live task rows for surfaces beyond the settings panel:
    /// id, state, artifacts, usage, push registration. Newest last.
    pub fn task_lines(&self) -> Vec<String> {
        let mut tasks: Vec<&A2aTask> = self.tasks.values().collect();
        tasks.sort_by_key(|t| t.updated_unix);
        if tasks.is_empty() {
            return vec!["no delegated tasks served yet".into()];
        }
        tasks
            .iter()
            .map(|t| {
                format!(
                    "{} · {} · {} artifact(s) · {} tokens · push {}",
                    t.id,
                    t.state.wire(),
                    t.artifacts.len(),
                    t.usage.tokens,
                    if self.push_configs.contains_key(&t.id) {
                        "registered"
                    } else {
                        "none"
                    }
                )
            })
            .collect()
    }
    fn handle_push_config_set(&mut self, id: Value, params: &Value) -> Value {
        let Some(task_id) = params.get("taskId").and_then(Value::as_str) else {
            return rpc_error(id, ERR_INVALID_PARAMS, "params.taskId is required");
        };
        if !self.tasks.contains_key(task_id) {
            return rpc_error(id, ERR_TASK_NOT_FOUND, &format!("task {task_id} not found"));
        }
        let Some(cfg) = params
            .get("pushNotificationConfig")
            .and_then(PushNotificationConfig::from_json)
        else {
            return rpc_error(
                id,
                ERR_INVALID_PARAMS,
                "params.pushNotificationConfig.url is required",
            );
        };
        self.push_configs.insert(task_id.to_string(), cfg);
        rpc_result(id, json!({ "taskId": task_id, "registered": true }))
    }
    fn handle_push_config_get(&self, id: Value, params: &Value) -> Value {
        let Some(task_id) = params.get("taskId").and_then(Value::as_str) else {
            return rpc_error(id, ERR_INVALID_PARAMS, "params.taskId is required");
        };
        match self.push_configs.get(task_id) {
            // URL only; the bearer token is never rendered back.
            Some(cfg) => rpc_result(
                id,
                json!({ "taskId": task_id, "pushNotificationConfig": { "url": cfg.url } }),
            ),
            None => rpc_error(
                id,
                ERR_TASK_NOT_FOUND,
                &format!("no push config for task {task_id}"),
            ),
        }
    }
    /// Deliver the task's final status event to its registered
    /// webhook (real HTTP via the transport seam, on a thread so a
    /// slow peer never blocks the listener). Outcomes logged.
    pub fn deliver_push(&mut self, task_id: &str) {
        if !self.push_enabled {
            return;
        }
        let (Some(cfg), Some(task)) = (
            self.push_configs.get(task_id).cloned(),
            self.tasks.get(task_id),
        ) else {
            return;
        };
        let event = StreamEvent::StatusUpdate {
            task_id: task.id.clone(),
            state: task.state,
            message: task.status_message.clone(),
            final_: task.is_terminal(),
        };
        let log = self.push_log.clone();
        let log_id = task_id.to_string();
        std::thread::spawn(move || {
            let outcome = match cfg.deliver(&HttpTransport, &event) {
                Ok(()) => format!("push delivered for task {log_id}"),
                Err(e) => format!("push failed for task {log_id}: {e}"),
            };
            if let Ok(mut entries) = log.lock() {
                entries.push(outcome);
                if entries.len() > 64 {
                    entries.drain(..32);
                }
            }
        });
    }

    /// SSE event sequence for a task, for a streaming transport to
    /// frame as `data: {...}\n\n` lines.
    pub fn stream_events_for(&self, task_id: &str) -> Vec<StreamEvent> {
        let Some(task) = self.tasks.get(task_id) else {
            return Vec::new();
        };
        let mut events = vec![StreamEvent::StatusUpdate {
            task_id: task.id.clone(),
            state: TaskState::Working,
            message: None,
            final_: false,
        }];
        for artifact in &task.artifacts {
            events.push(StreamEvent::ArtifactUpdate {
                task_id: task.id.clone(),
                artifact: artifact.clone(),
                append: false,
                last_chunk: true,
            });
        }
        events.push(StreamEvent::StatusUpdate {
            task_id: task.id.clone(),
            state: task.state,
            message: task.status_message.clone(),
            final_: task.is_terminal(),
        });
        events
    }
    /// Render stream events as an SSE body.
    pub fn render_sse(events: &[StreamEvent]) -> String {
        let mut out = String::new();
        for event in events {
            out.push_str("data: ");
            out.push_str(&json!({ "jsonrpc": "2.0", "result": event.to_json() }).to_string());
            out.push_str("\n\n");
        }
        out
    }
}
pub(super) fn rpc_result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}
pub(super) fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0", "id": id,
        "error": { "code": code, "message": message },
    })
}

#[cfg(test)]
mod tests {
    use super::super::*;

    struct CountingHandler {
        runs: Rc<RefCell<usize>>,
        usage: Usage,
    }
    impl TaskHandler for CountingHandler {
        fn handle(&mut self, request: &ServerTaskRequest, _now: i64) -> ServerOutcome {
            *self.runs.borrow_mut() += 1;
            ServerOutcome::Completed {
                artifacts: vec![Artifact::text("a1", "out", request.message.text_content())],
                message: Some("done".into()),
                usage: self.usage,
            }
        }
    }
    fn send_request(terms: &DelegationContract, text: &str) -> Value {
        let mut message = A2aMessage::text("m1", MessageRole::User, text);
        terms.attach_to(&mut message);
        json!({
            "jsonrpc": "2.0", "id": 7, "method": "message/send",
            "params": { "message": message.to_json() },
        })
    }
    #[test]
    fn server_send_dedupe_get_cancel_propagation() {
        let runs = Rc::new(RefCell::new(0usize));
        let handler = CountingHandler {
            runs: runs.clone(),
            usage: Usage {
                tokens: 10,
                cost_cents: 1,
                tool_calls: 1,
            },
        };
        let mut server = A2aServer::new(
            term_ed_agent_card("https://me.example/a2a", "0.1.0"),
            Box::new(handler),
        );
        // Card discovery over the HTTP routing seam.
        let (status, card) = server.handle_http("GET", AGENT_CARD_PATH, "", 1_000);
        assert_eq!(status, 200);
        assert_eq!(card["name"], json!("term-ed"));
        assert_eq!(server.handle_http("GET", "/nope", "", 1_000).0, 404);
        let terms = contract();
        let response = server.handle_jsonrpc(&send_request(&terms, "do it"), 1_000);
        let parent_id = response["result"]["id"]
            .as_str()
            .expect("task id")
            .to_string();
        assert_eq!(response["result"]["status"]["state"], json!("completed"));
        let artifact = &response["result"]["artifacts"][0];
        assert_eq!(
            artifact["metadata"][PROVENANCE_METADATA_KEY]["contractId"],
            json!("c1")
        );
        // Duplicate delivery: same task, handler not re-run.
        let dupe = server.handle_jsonrpc(&send_request(&terms, "do it"), 1_001);
        assert_eq!(dupe["result"]["id"], json!(parent_id));
        assert_eq!(*runs.borrow(), 1);
        // Child task under the parent, then cancel the parent.
        let mut child_terms = contract()
            .child_contract("c2", "sub", "idem-child", Usage::default())
            .expect("child terms");
        child_terms.parent_task_id = Some(parent_id.clone());
        let child = server.handle_jsonrpc(&send_request(&child_terms, "subtask"), 1_002);
        let child_id = child["result"]["id"]
            .as_str()
            .expect("child id")
            .to_string();
        // Both already completed: cancel reports terminal state.
        let canceled = server.handle_jsonrpc(
            &json!({ "jsonrpc": "2.0", "id": 8, "method": "tasks/cancel",
                     "params": { "id": parent_id } }),
            1_003,
        );
        assert_eq!(canceled["result"]["status"]["state"], json!("completed"));
        let fetched = server.handle_jsonrpc(
            &json!({ "jsonrpc": "2.0", "id": 9, "method": "tasks/get",
                     "params": { "id": child_id } }),
            1_004,
        );
        assert_eq!(fetched["result"]["status"]["state"], json!("completed"));
        // Unknown task / method / version mismatch are typed errors.
        let missing = server.handle_jsonrpc(
            &json!({ "jsonrpc": "2.0", "id": 10, "method": "tasks/get",
                     "params": { "id": "ghost" } }),
            1_005,
        );
        assert_eq!(missing["error"]["code"], json!(ERR_TASK_NOT_FOUND));
        let unknown = server.handle_jsonrpc(
            &json!({ "jsonrpc": "2.0", "id": 11, "method": "tasks/explode", "params": {} }),
            1_005,
        );
        assert_eq!(unknown["error"]["code"], json!(ERR_METHOD_NOT_FOUND));
        let mut versioned = send_request(&contract(), "hi");
        versioned["params"]["protocolVersion"] = json!("2.0.0");
        let mismatch = server.handle_jsonrpc(&versioned, 1_005);
        assert_eq!(
            mismatch["error"]["code"],
            json!(ERR_SCHEMA_VERSION_MISMATCH)
        );
        // Unapproved contract is refused server-side too.
        let gated = contract().requiring_approval();
        let mut gated = gated;
        gated.idempotency_key = "idem-gated".into();
        let refused = server.handle_jsonrpc(&send_request(&gated, "hi"), 1_006);
        assert_eq!(refused["error"]["code"], json!(ERR_CONTRACT_VIOLATION));
    }
    #[test]
    fn server_cancel_live_tree_and_budget_exhaustion() {
        struct WorkingHandler;
        impl TaskHandler for WorkingHandler {
            fn handle(&mut self, _request: &ServerTaskRequest, _now: i64) -> ServerOutcome {
                ServerOutcome::Working {
                    message: Some("on it".into()),
                    usage: Usage::default(),
                }
            }
        }
        let mut server = A2aServer::new(
            term_ed_agent_card("https://me.example/a2a", "0.1.0"),
            Box::new(WorkingHandler),
        );
        let parent = server.handle_jsonrpc(&send_request(&contract(), "parent"), 1_000);
        let parent_id = parent["result"]["id"].as_str().expect("parent").to_string();
        let mut child_terms = contract()
            .child_contract("c2", "sub", "idem-child", Usage::default())
            .expect("child");
        child_terms.parent_task_id = Some(parent_id.clone());
        let child = server.handle_jsonrpc(&send_request(&child_terms, "child"), 1_001);
        let child_id = child["result"]["id"].as_str().expect("child").to_string();
        let canceled = server.handle_jsonrpc(
            &json!({ "jsonrpc": "2.0", "id": 3, "method": "tasks/cancel",
                     "params": { "id": parent_id } }),
            1_002,
        );
        assert_eq!(canceled["result"]["status"]["state"], json!("canceled"));
        assert_eq!(
            server.task(&child_id).map(|t| t.state),
            Some(TaskState::Canceled),
            "cancellation propagates to descendants"
        );
        // Over-budget completion becomes terminal budget failure.
        let runs = Rc::new(RefCell::new(0usize));
        let greedy = CountingHandler {
            runs,
            usage: Usage {
                tokens: 999_999,
                cost_cents: 0,
                tool_calls: 0,
            },
        };
        let mut server = A2aServer::new(
            term_ed_agent_card("https://me.example/a2a", "0.1.0"),
            Box::new(greedy),
        );
        let response = server.handle_jsonrpc(&send_request(&contract(), "burn"), 1_000);
        assert_eq!(response["result"]["status"]["state"], json!("failed"));
        assert_eq!(
            response["result"]["metadata"]["term-ed/failure"]["kind"],
            json!("budget-exhausted")
        );
        // Health evaluation: stall + deadline + budget + terminal.
        let mut task = A2aTask::new("t", "ctx", 100);
        task.state = TaskState::Working;
        assert_eq!(
            evaluate_task_health(&task, None, 200, 50),
            TaskHealth::Stalled { silent_secs: 100 }
        );
        assert_eq!(
            evaluate_task_health(&task, Some(&contract()), 3_000, 0),
            TaskHealth::DeadlineExceeded
        );
        task.state = TaskState::Failed;
        assert_eq!(
            evaluate_task_health(&task, None, 3_000, 0),
            TaskHealth::Terminal
        );
    }
    #[test]
    fn push_config_set_get_and_param_registration() {
        let card = term_ed_agent_card("https://me.example/a2a", "0.1.0");
        let mut server = A2aServer::new(card, Box::new(EchoHandler));
        server.push_enabled = false; // registration only; no webhook call
        let message = A2aMessage::text("m1", MessageRole::User, "hi");
        let resp = server.handle_jsonrpc(
            &json!({
                "jsonrpc": "2.0", "id": 1, "method": "message/send",
                "params": {
                    "message": message.to_json(),
                    "configuration": { "pushNotificationConfig": {
                        "url": "https://peer.example/hook", "token": "sekret"
                    }}
                }
            }),
            1_000,
        );
        let task_id = resp["result"]["id"].as_str().unwrap().to_string();
        assert_eq!(server.push_config_count(), 1);
        let got = server.handle_jsonrpc(
            &json!({
                "jsonrpc": "2.0", "id": 2,
                "method": "tasks/pushNotificationConfig/get",
                "params": { "taskId": task_id }
            }),
            1_000,
        );
        assert_eq!(
            got["result"]["pushNotificationConfig"]["url"],
            json!("https://peer.example/hook")
        );
        assert!(!got.to_string().contains("sekret"));
        let set = server.handle_jsonrpc(
            &json!({
                "jsonrpc": "2.0", "id": 3,
                "method": "tasks/pushNotificationConfig/set",
                "params": { "taskId": "missing",
                    "pushNotificationConfig": { "url": "https://x.example/h" } }
            }),
            1_000,
        );
        assert_eq!(set["error"]["code"], json!(ERR_TASK_NOT_FOUND));
    }


    #[test]
    fn agent_routed_handler_gates_then_answers() {
        // One sequential test: the executor slot is process-wide.
        register_agent_executor(None);
        let mut handler = AgentRoutedHandler;
        let request = ServerTaskRequest {
            task_id: "t1".into(),
            context_id: "c1".into(),
            message: A2aMessage::text("m1", MessageRole::User, "do the thing"),
            contract: None,
        };
        assert!(matches!(
            handler.handle(&request, 1_000),
            ServerOutcome::AuthRequired { .. }
        ));
        let empty = ServerTaskRequest {
            message: A2aMessage::text("m2", MessageRole::User, "  "),
            ..request.clone()
        };
        assert!(matches!(
            handler.handle(&empty, 1_000),
            ServerOutcome::InputRequired { .. }
        ));
        register_agent_executor(Some(std::sync::Arc::new(|task: &AgentTask| {
            Ok(AgentAnswer {
                text: format!("answered: {}", task.text),
                usage: Usage { tokens: 7, cost_cents: 0, tool_calls: 0 },
            })
        })));
        match handler.handle(&request, 1_000) {
            ServerOutcome::Completed { artifacts, usage, .. } => {
                assert_eq!(usage.tokens, 7);
                assert_eq!(artifacts.len(), 1);
            }
            other => panic!("expected Completed, got {other:?}"),
        }
        register_agent_executor(None);
    }
}
