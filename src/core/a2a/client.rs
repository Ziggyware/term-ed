//! A2A client for one peer endpoint.
#[allow(unused_imports)]
use super::*;

// ---------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------
/// A2A client for one peer endpoint. Tracks submitted tasks by id
/// and by idempotency key (duplicate submission returns the
/// existing task without another wire call), parent/child links
/// for cancellation propagation, and the discovered card.
pub struct A2aClient {
    pub(super) endpoint: String,
    pub(super) auth_header: Option<(String, String)>,
    pub(super) transport: Box<dyn A2aTransport>,
    pub(super) card: Option<AgentCard>,
    pub(super) next_rpc_id: u64,
    pub(super) tasks: HashMap<String, A2aTask>,
    pub(super) task_by_idempotency: HashMap<String, String>,
    pub(super) children: HashMap<String, Vec<String>>,
}
impl A2aClient {
    pub fn new_http(endpoint: impl Into<String>) -> Self {
        A2aClient::with_transport(endpoint, Box::new(HttpTransport))
    }
    pub fn with_transport(endpoint: impl Into<String>, transport: Box<dyn A2aTransport>) -> Self {
        A2aClient {
            endpoint: endpoint.into().trim_end_matches('/').to_string(),
            auth_header: None,
            transport,
            card: None,
            next_rpc_id: 1,
            tasks: HashMap::new(),
            task_by_idempotency: HashMap::new(),
            children: HashMap::new(),
        }
    }
    pub fn with_bearer_token(mut self, token: impl Into<String>) -> Self {
        self.auth_header = Some(("Authorization".into(), format!("Bearer {}", token.into())));
        self
    }
    pub fn with_auth_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.auth_header = Some((name.into(), value.into()));
        self
    }
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }
    pub fn card(&self) -> Option<&AgentCard> {
        self.card.as_ref()
    }
    pub fn tracked_task(&self, task_id: &str) -> Option<&A2aTask> {
        self.tasks.get(task_id)
    }
    pub(super) fn headers(&self, accept: &str) -> Vec<(String, String)> {
        let mut headers = vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("Accept".to_string(), accept.to_string()),
        ];
        if let Some((name, value)) = &self.auth_header {
            headers.push((name.clone(), value.clone()));
        }
        headers
    }
    /// Fetch and validate the peer's Agent Card, trying the current
    /// well-known path then the legacy alias on 404. The card's
    /// endpoint replaces the discovery base for later calls.
    pub fn discover(&mut self) -> Result<AgentCard, A2aError> {
        let primary = discovery_url(&self.endpoint);
        let (status, body) =
            self.transport
                .request("GET", &primary, &self.headers("application/json"), "")?;
        let (status, body) = if status == 404 && !primary.ends_with(LEGACY_AGENT_CARD_PATH) {
            let legacy = format!(
                "{}{}",
                primary.trim_end_matches(AGENT_CARD_PATH),
                LEGACY_AGENT_CARD_PATH
            );
            self.transport
                .request("GET", &legacy, &self.headers("application/json"), "")?
        } else {
            (status, body)
        };
        if status == 401 || status == 403 {
            return Err(A2aError::AuthRequired(format!(
                "agent card discovery returned HTTP {status}"
            )));
        }
        if !(200..300).contains(&status) {
            return Err(A2aError::Http { status, body });
        }
        let card = AgentCard::from_json_text(&body)?;
        card.check_compatible()?;
        self.endpoint = card.url.trim_end_matches('/').to_string();
        self.card = Some(card.clone());
        Ok(card)
    }
    pub(super) fn rpc(&mut self, method: &str, params: Value) -> Result<Value, A2aError> {
        let id = self.next_rpc_id;
        self.next_rpc_id += 1;
        let request = json!({
            "jsonrpc": "2.0", "id": id, "method": method, "params": params,
        });
        let (status, body) = self.transport.request(
            "POST",
            &self.endpoint.clone(),
            &self.headers("application/json"),
            &request.to_string(),
        )?;
        if status == 401 || status == 403 {
            return Err(A2aError::AuthRequired(format!(
                "{method} returned HTTP {status}"
            )));
        }
        if !(200..300).contains(&status) {
            return Err(A2aError::Http { status, body });
        }
        let value: Value = serde_json::from_str(&body)
            .map_err(|e| A2aError::Protocol(format!("{method} response is not JSON: {e}")))?;
        if let Some(error) = value.get("error").and_then(Value::as_object) {
            let code = error.get("code").and_then(Value::as_i64).unwrap_or(0);
            let message = str_field(error, "message").unwrap_or_default().to_string();
            return Err(match code {
                ERR_TASK_NOT_FOUND => A2aError::UnknownTask(message),
                ERR_SCHEMA_VERSION_MISMATCH => A2aError::SchemaVersionMismatch {
                    expected: PROTOCOL_VERSION.to_string(),
                    found: message,
                },
                ERR_CONTRACT_VIOLATION => A2aError::ContractViolation(message),
                _ => A2aError::JsonRpc { code, message },
            });
        }
        value
            .get("result")
            .cloned()
            .ok_or_else(|| A2aError::Protocol(format!("{method} response has no result")))
    }
    pub(super) fn register(&mut self, task: A2aTask, contract: Option<&DelegationContract>) -> A2aTask {
        if let Some(contract) = contract {
            self.task_by_idempotency
                .insert(contract.idempotency_key.clone(), task.id.clone());
            if let Some(parent) = &contract.parent_task_id {
                let siblings = self.children.entry(parent.clone()).or_default();
                if !siblings.contains(&task.id) {
                    siblings.push(task.id.clone());
                }
            }
        }
        self.tasks.insert(task.id.clone(), task.clone());
        task
    }
    /// Submit work (`message/send`). The contract is validated
    /// locally first — approval, depth, deadline — so a refused
    /// delegation never reaches the wire. Re-submitting the same
    /// idempotency key returns the tracked task (dedupe).
    pub fn submit(
        &mut self,
        mut message: A2aMessage,
        contract: Option<&DelegationContract>,
        blocking: bool,
        now_unix: i64,
    ) -> Result<A2aTask, A2aError> {
        if let Some(contract) = contract {
            contract.validate(now_unix)?;
            if let Some(existing_id) = self.task_by_idempotency.get(&contract.idempotency_key) {
                if let Some(existing) = self.tasks.get(existing_id) {
                    return Ok(existing.clone());
                }
            }
            contract.attach_to(&mut message);
        }
        if message.message_id.is_empty() {
            message.message_id = make_id("msg", &message.text_content(), self.next_rpc_id);
        }
        let params = json!({
            "message": message.to_json(),
            "configuration": {
                "acceptedOutputModes": ["text/plain", "application/json"],
                "blocking": blocking,
            },
        });
        let result = self.rpc("message/send", params)?;
        let mut task = parse_task_or_message(&result, &message, now_unix)?;
        task.updated_unix = now_unix;
        if let Some(contract) = contract {
            task.parent_task_id = contract.parent_task_id.clone();
            task.metadata
                .insert(DELEGATION_METADATA_KEY.into(), contract.to_metadata());
        }
        Ok(self.register(task, contract))
    }
    /// Submit and consume the SSE stream (`message/stream`),
    /// applying every event to the tracked task. Events are
    /// returned alongside the final task for surface rendering.
    pub fn submit_streaming(
        &mut self,
        mut message: A2aMessage,
        contract: Option<&DelegationContract>,
        now_unix: i64,
    ) -> Result<(A2aTask, Vec<StreamEvent>), A2aError> {
        if let Some(contract) = contract {
            contract.validate(now_unix)?;
            if let Some(existing_id) = self.task_by_idempotency.get(&contract.idempotency_key) {
                if let Some(existing) = self.tasks.get(existing_id) {
                    return Ok((existing.clone(), Vec::new()));
                }
            }
            contract.attach_to(&mut message);
        }
        if let Some(card) = &self.card {
            if !card.capabilities.streaming {
                return Err(A2aError::Protocol(format!(
                    "peer {} does not advertise streaming; use submit()",
                    card.name
                )));
            }
        }
        if message.message_id.is_empty() {
            message.message_id = make_id("msg", &message.text_content(), self.next_rpc_id);
        }
        let id = self.next_rpc_id;
        self.next_rpc_id += 1;
        let request = json!({
            "jsonrpc": "2.0", "id": id, "method": "message/stream",
            "params": { "message": message.to_json() },
        });
        let (status, body) = self.transport.request(
            "POST",
            &self.endpoint.clone(),
            &self.headers("text/event-stream"),
            &request.to_string(),
        )?;
        if status == 401 || status == 403 {
            return Err(A2aError::AuthRequired(format!(
                "message/stream returned HTTP {status}"
            )));
        }
        if !(200..300).contains(&status) {
            return Err(A2aError::Http { status, body });
        }
        let events = parse_sse(&body);
        if events.is_empty() {
            return Err(A2aError::Protocol(
                "message/stream returned no parseable SSE events".into(),
            ));
        }
        let mut task: Option<A2aTask> = None;
        for event in &events {
            match event {
                StreamEvent::Task(incoming) if task.is_none() => {
                    let mut seeded = incoming.clone();
                    seeded.updated_unix = now_unix;
                    task = Some(seeded);
                }
                _ => {
                    if let Some(current) = task.as_mut() {
                        apply_stream_event(current, event, now_unix)?;
                    } else if let StreamEvent::RpcError { code, message } = event {
                        return Err(A2aError::JsonRpc {
                            code: *code,
                            message: message.clone(),
                        });
                    }
                }
            }
        }
        let mut task =
            task.ok_or_else(|| A2aError::Protocol("message/stream never delivered a task".into()))?;
        if let Some(contract) = contract {
            task.parent_task_id = contract.parent_task_id.clone();
            task.metadata
                .insert(DELEGATION_METADATA_KEY.into(), contract.to_metadata());
            contract.check_usage(task.usage)?;
        }
        Ok((self.register(task, contract), events))
    }
    /// `message/stream` consumed incrementally off the socket: each
    /// SSE event is folded into the tracked task and handed to
    /// `on_event` as it arrives, never waiting for the full body.
    /// (The transport-trait `submit_streaming` remains for scripted
    /// peers; this is the production HTTP path.)
    pub fn submit_streaming_incremental(
        &mut self,
        mut message: A2aMessage,
        contract: Option<&DelegationContract>,
        now_unix: i64,
        on_event: &mut dyn FnMut(&StreamEvent),
    ) -> Result<A2aTask, A2aError> {
        if let Some(contract) = contract {
            contract.validate(now_unix)?;
            if let Some(existing_id) = self.task_by_idempotency.get(&contract.idempotency_key) {
                if let Some(existing) = self.tasks.get(existing_id) {
                    return Ok(existing.clone());
                }
            }
            contract.attach_to(&mut message);
        }
        if message.message_id.is_empty() {
            message.message_id = make_id("msg", &message.text_content(), self.next_rpc_id);
        }
        let id = self.next_rpc_id;
        self.next_rpc_id += 1;
        let request = json!({
            "jsonrpc": "2.0", "id": id, "method": "message/stream",
            "params": { "message": message.to_json() },
        });
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(std::time::Duration::from_secs(10)))
            .build()
            .new_agent();
        let mut req = agent
            .post(&self.endpoint)
            .header("Content-Type", "application/json")
            .header("Accept", "text/event-stream");
        if let Some((name, value)) = &self.auth_header {
            req = req.header(name, value);
        }
        let resp = req
            .send(request.to_string())
            .map_err(|e| A2aError::Transport(format!("message/stream: {e}")))?;
        let status = resp.status().as_u16();
        if status == 401 || status == 403 {
            return Err(A2aError::AuthRequired(format!(
                "message/stream returned HTTP {status}"
            )));
        }
        if !(200..300).contains(&status) {
            return Err(A2aError::Http {
                status,
                body: String::new(),
            });
        }
        let reader = std::io::BufReader::new(resp.into_body().into_reader());
        let mut task: Option<A2aTask> = None;
        let mut rpc_error: Option<A2aError> = None;
        stream_events_from_reader(reader, &mut |event| {
            on_event(event);
            match event {
                StreamEvent::Task(incoming) if task.is_none() => {
                    let mut seeded = incoming.clone();
                    seeded.updated_unix = now_unix;
                    task = Some(seeded);
                }
                StreamEvent::RpcError { code, message } => {
                    rpc_error = Some(A2aError::JsonRpc {
                        code: *code,
                        message: message.clone(),
                    });
                    return false;
                }
                _ => {
                    if let Some(current) = task.as_mut() {
                        let _ = apply_stream_event(current, event, now_unix);
                    }
                }
            }
            true
        })?;
        if let Some(error) = rpc_error {
            return Err(error);
        }
        let mut task = task.ok_or_else(|| {
            A2aError::Protocol("message/stream never delivered a task".into())
        })?;
        if let Some(contract) = contract {
            task.parent_task_id = contract.parent_task_id.clone();
            task.metadata
                .insert(DELEGATION_METADATA_KEY.into(), contract.to_metadata());
            contract.check_usage(task.usage)?;
        }
        Ok(self.register(task, contract))
    }

    /// Fetch current task state (`tasks/get`) and reconcile it with
    /// the tracked copy through the state machine.
    pub fn get_task(&mut self, task_id: &str, now_unix: i64) -> Result<A2aTask, A2aError> {
        let result = self.rpc("tasks/get", json!({ "id": task_id, "historyLength": 20 }))?;
        let incoming = A2aTask::from_json(&result)?;
        match self.tasks.get_mut(task_id) {
            Some(tracked) => {
                apply_stream_event(tracked, &StreamEvent::Task(incoming), now_unix)?;
                Ok(tracked.clone())
            }
            None => {
                let mut task = incoming;
                task.updated_unix = now_unix;
                self.tasks.insert(task.id.clone(), task.clone());
                Ok(task)
            }
        }
    }
    /// Register a push webhook for a task
    /// (`tasks/pushNotificationConfig/set`). The token, if any, is
    /// sent to the peer only; it is never logged or rendered.
    pub fn set_push_config(
        &mut self,
        task_id: &str,
        config: &PushNotificationConfig,
    ) -> Result<(), A2aError> {
        let mut cfg = json!({ "url": config.url });
        if let Some(token) = &config.token {
            cfg["token"] = json!(token);
        }
        self.rpc(
            "tasks/pushNotificationConfig/set",
            json!({ "taskId": task_id, "pushNotificationConfig": cfg }),
        )?;
        Ok(())
    }
    /// Read back the registered push URL for a task
    /// (`tasks/pushNotificationConfig/get`); peers must not echo
    /// the token, and this client never asks for it.
    pub fn get_push_config(&mut self, task_id: &str) -> Result<Option<String>, A2aError> {
        let result = self.rpc(
            "tasks/pushNotificationConfig/get",
            json!({ "taskId": task_id }),
        )?;
        Ok(result
            .pointer("/pushNotificationConfig/url")
            .and_then(Value::as_str)
            .map(str::to_string))
    }
    /// OAuth 2.0 client-credentials execution core (round 42):
    /// exchange env-named client credentials at the peer's token
    /// endpoint and install the bearer. Gated states are named,
    /// never faked: no token endpoint configured, credential env
    /// vars unset, or a non-200 token response each refuse with
    /// the exact gate. Secret values never leave this call.
    pub fn oauth_client_credentials(
        &mut self,
        token_endpoint: &str,
        client_id_env: &str,
        client_secret_env: &str,
        scope: Option<&str>,
    ) -> Result<String, A2aError> {
        if token_endpoint.trim().is_empty() {
            return Err(A2aError::AuthRequired(
                "oauth gated: no token endpoint configured for this peer".into(),
            ));
        }
        let client_id = std::env::var(client_id_env).map_err(|_| {
            A2aError::AuthRequired(format!(
                "oauth gated: credential env var {client_id_env} is not set"
            ))
        })?;
        let client_secret = std::env::var(client_secret_env).map_err(|_| {
            A2aError::AuthRequired(format!(
                "oauth gated: credential env var {client_secret_env} is not set"
            ))
        })?;
        let mut form = format!(
            "grant_type=client_credentials&client_id={}&client_secret={}",
            url_encode(&client_id),
            url_encode(&client_secret),
        );
        if let Some(scope) = scope.filter(|s| !s.trim().is_empty()) {
            form.push_str(&format!("&scope={}", url_encode(scope)));
        }
        let (status, body) = self.transport.request(
            "POST",
            token_endpoint,
            &[(
                "Content-Type".to_string(),
                "application/x-www-form-urlencoded".to_string(),
            )],
            &form,
        )?;
        if status != 200 {
            // Error bodies can echo request fields; status only.
            return Err(A2aError::AuthRequired(format!(
                "oauth token endpoint returned HTTP {status}"
            )));
        }
        let value: Value = serde_json::from_str(&body).map_err(|e| {
            A2aError::Protocol(format!("oauth token response is not JSON: {e}"))
        })?;
        let token = value
            .get("access_token")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .ok_or_else(|| {
                A2aError::Protocol("oauth token response has no access_token".into())
            })?
            .to_string();
        let token_type = value
            .get("token_type")
            .and_then(Value::as_str)
            .unwrap_or("Bearer")
            .to_string();
        self.auth_header = Some((
            "Authorization".into(),
            format!("{token_type} {token}"),
        ));
        Ok(format!(
            "oauth bearer installed (type {token_type}, expires_in {})",
            value
                .get("expires_in")
                .and_then(Value::as_u64)
                .map(|s| format!("{s}s"))
                .unwrap_or_else(|| "unstated".into())
        ))
    }
    /// Cancel one task (`tasks/cancel`). Already-terminal tasks
    /// report their state instead of erroring (idempotent cancel).
    pub fn cancel_task(&mut self, task_id: &str, now_unix: i64) -> Result<A2aTask, A2aError> {
        if let Some(tracked) = self.tasks.get(task_id) {
            if tracked.is_terminal() {
                return Ok(tracked.clone());
            }
        }
        let result = self.rpc("tasks/cancel", json!({ "id": task_id }))?;
        let incoming = A2aTask::from_json(&result)?;
        match self.tasks.get_mut(task_id) {
            Some(tracked) => {
                // A peer may answer canceled from any live state.
                if tracked.state.can_transition_to(incoming.state) {
                    tracked.transition(incoming.state, incoming.status_message, now_unix)?;
                } else {
                    tracked.state = incoming.state;
                    tracked.updated_unix = now_unix;
                }
                Ok(tracked.clone())
            }
            None => {
                let mut task = incoming;
                task.updated_unix = now_unix;
                self.tasks.insert(task.id.clone(), task.clone());
                Ok(task)
            }
        }
    }
    /// Cancel a task and every tracked descendant, children first,
    /// so no subdelegation outlives its parent. Per-task failures
    /// are collected, not fatal to the rest of the tree.
    pub fn cancel_tree(
        &mut self,
        task_id: &str,
        now_unix: i64,
    ) -> Vec<(String, Result<A2aTask, A2aError>)> {
        let mut order: Vec<String> = Vec::new();
        let mut stack: Vec<String> = vec![task_id.to_string()];
        while let Some(current) = stack.pop() {
            if order.contains(&current) {
                continue;
            }
            order.push(current.clone());
            if let Some(kids) = self.children.get(&current) {
                stack.extend(kids.iter().cloned());
            }
        }
        order.reverse(); // descendants before ancestors
        order
            .into_iter()
            .map(|id| {
                let outcome = self.cancel_task(&id, now_unix);
                (id, outcome)
            })
            .collect()
    }
    /// Poll `tasks/get` until terminal or attempts run out. The
    /// caller owns sleeping (`sleep` between attempts) so core
    /// stays clock-free; deadline/budget breaches fail the tracked
    /// task terminally instead of polling forever.
    pub fn poll_until_terminal(
        &mut self,
        task_id: &str,
        contract: Option<&DelegationContract>,
        max_attempts: usize,
        now_unix: i64,
        sleep: &mut dyn FnMut(),
    ) -> Result<A2aTask, A2aError> {
        let mut task = self
            .tasks
            .get(task_id)
            .cloned()
            .ok_or_else(|| A2aError::UnknownTask(task_id.to_string()))?;
        for attempt in 0..max_attempts.max(1) {
            if task.is_terminal() {
                return Ok(task);
            }
            if let Some(contract) = contract {
                contract.check_deadline(now_unix)?;
                contract.check_usage(task.usage)?;
            }
            if attempt > 0 {
                sleep();
            }
            task = self.get_task(task_id, now_unix)?;
        }
        Ok(task)
    }
}
/// `message/send` may answer with a Task or a bare Message (simple
/// peers); a message becomes a completed task wrapping it.
pub(super) fn parse_task_or_message(
    result: &Value,
    sent: &A2aMessage,
    now_unix: i64,
) -> Result<A2aTask, A2aError> {
    let kind = result.get("kind").and_then(Value::as_str).unwrap_or("");
    if kind == "message" || (result.get("parts").is_some() && result.get("status").is_none()) {
        let reply = A2aMessage::from_json(result)
            .ok_or_else(|| A2aError::Protocol("message/send reply is not a message".into()))?;
        let mut task = A2aTask::new(
            make_id("task", &sent.message_id, 0),
            sent.context_id.clone().unwrap_or_default(),
            now_unix,
        );
        task.state = TaskState::Completed;
        task.history = vec![sent.clone(), reply.clone()];
        task.status_message = Some(reply);
        Ok(task)
    } else {
        A2aTask::from_json(result)
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn client_discover_submit_dedupe_get_cancel() {
        let task_json = json!({
            "kind": "task", "id": "task-1", "contextId": "ctx-1",
            "status": { "state": "working" }, "artifacts": [], "history": [],
        });
        let done_json = json!({
            "kind": "task", "id": "task-1", "contextId": "ctx-1",
            "status": { "state": "completed" },
            "artifacts": [{ "artifactId": "a1", "name": "out",
                            "parts": [{ "kind": "text", "text": "done" }] }],
            "history": [],
        });
        let (transport, calls) = FakeTransport::new(vec![
            (200, peer_card_json("0.3.0")),
            (
                200,
                json!({ "jsonrpc": "2.0", "id": 1, "result": task_json }).to_string(),
            ),
            (
                200,
                json!({ "jsonrpc": "2.0", "id": 2, "result": done_json }).to_string(),
            ),
        ]);
        let mut client = A2aClient::with_transport("https://review.example", Box::new(transport))
            .with_bearer_token("secret");
        let card = client.discover().expect("discover");
        assert_eq!(client.endpoint(), "https://review.example/a2a");
        assert_eq!(card.name, "Review Bot");
        let terms = contract();
        let message = A2aMessage::text("m1", MessageRole::User, "review this");
        let submitted = client
            .submit(message.clone(), Some(&terms), false, 1_000)
            .expect("submit");
        assert_eq!(submitted.state, TaskState::Working);
        // Duplicate submission: same idempotency key, no wire call.
        let again = client
            .submit(message, Some(&terms), false, 1_001)
            .expect("dedupe");
        assert_eq!(again.id, "task-1");
        assert_eq!(calls.borrow().len(), 2);
        assert!(calls.borrow()[1].2.contains("term-ed/delegation"));
        let fetched = client.get_task("task-1", 1_002).expect("get");
        assert_eq!(fetched.state, TaskState::Completed);
        assert_eq!(fetched.artifacts.len(), 1);
        // Terminal cancel is idempotent, no wire call.
        let canceled = client
            .cancel_task("task-1", 1_003)
            .expect("cancel terminal");
        assert_eq!(canceled.state, TaskState::Completed);
        assert_eq!(calls.borrow().len(), 3);
        // Unapproved contract never reaches the wire.
        let gated = contract().requiring_approval();
        let mut gated = gated;
        gated.idempotency_key = "idem-gated".into();
        assert!(matches!(
            client.submit(
                A2aMessage::text("m2", MessageRole::User, "x"),
                Some(&gated),
                false,
                1_000
            ),
            Err(A2aError::ApprovalRequired { .. })
        ));
        assert_eq!(calls.borrow().len(), 3);
    }

    #[test]
    fn client_push_config_and_oauth_gates() {
        let (transport, calls) = FakeTransport::new(vec![
            (
                200,
                json!({ "jsonrpc": "2.0", "id": 1,
                        "result": { "taskId": "task-1", "registered": true } })
                .to_string(),
            ),
            (
                200,
                json!({ "jsonrpc": "2.0", "id": 2,
                        "result": { "taskId": "task-1",
                            "pushNotificationConfig": { "url": "https://me.example/hook" } } })
                .to_string(),
            ),
            (
                200,
                json!({ "access_token": "tok", "token_type": "Bearer",
                        "expires_in": 3600 })
                .to_string(),
            ),
        ]);
        let mut client =
            A2aClient::with_transport("https://peer.example/a2a", Box::new(transport));
        client
            .set_push_config(
                "task-1",
                &PushNotificationConfig {
                    url: "https://me.example/hook".into(),
                    token: Some("hook-secret".into()),
                },
            )
            .expect("set push");
        assert_eq!(
            client.get_push_config("task-1").expect("get push").as_deref(),
            Some("https://me.example/hook")
        );
        // Gated: no endpoint, then unset credential env vars.
        assert!(matches!(
            client.oauth_client_credentials("", "X_ID", "X_SECRET", None),
            Err(A2aError::AuthRequired(_))
        ));
        assert!(matches!(
            client.oauth_client_credentials(
                "https://peer.example/token",
                "TERM_ED_A2A_TEST_UNSET_ID",
                "TERM_ED_A2A_TEST_UNSET_SECRET",
                None
            ),
            Err(A2aError::AuthRequired(_))
        ));
        // Executed: env-named credentials exchange for a bearer.
        std::env::set_var("TERM_ED_A2A_TEST_ID", "cid");
        std::env::set_var("TERM_ED_A2A_TEST_SECRET", "csecret");
        let state = client
            .oauth_client_credentials(
                "https://peer.example/token",
                "TERM_ED_A2A_TEST_ID",
                "TERM_ED_A2A_TEST_SECRET",
                Some("a2a:delegate"),
            )
            .expect("oauth exchange");
        assert!(state.contains("bearer installed"));
        assert!(!state.contains("tok"));
        assert_eq!(calls.borrow().len(), 3);
        assert!(calls.borrow()[2].2.contains("grant_type=client_credentials"));
    }
}

/// Minimal form-urlencoding for OAuth client credentials.
fn url_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}
