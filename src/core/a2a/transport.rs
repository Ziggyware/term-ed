//! Transport seam, SSE streaming, and the task-stream reducer.
#[allow(unused_imports)]
use super::*;

// ---------------------------------------------------------------------
// Transport + SSE streaming
// ---------------------------------------------------------------------
/// Minimal HTTP transport seam: real ureq in production, scripted
/// fakes in tests. Returns (status, body); non-2xx is data.
pub trait A2aTransport {
    fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: &str,
    ) -> Result<(u16, String), A2aError>;
}
/// Production transport over the shared core HTTP executor.
#[derive(Debug, Clone, Copy, Default)]
pub struct HttpTransport;
impl A2aTransport for HttpTransport {
    fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: &str,
    ) -> Result<(u16, String), A2aError> {
        let request = HttpRequest {
            name: "a2a".to_string(),
            method: method.to_string(),
            url: url.to_string(),
            headers: headers.to_vec(),
            body: body.to_string(),
        };
        let response = http_execute(&request).map_err(A2aError::Transport)?;
        Ok((response.status, response.body))
    }
}
/// One parsed streaming update (`message/stream` SSE payload).
#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    Task(A2aTask),
    Message(A2aMessage),
    StatusUpdate {
        task_id: String,
        state: TaskState,
        message: Option<A2aMessage>,
        final_: bool,
    },
    ArtifactUpdate {
        task_id: String,
        artifact: Artifact,
        append: bool,
        last_chunk: bool,
    },
    RpcError {
        code: i64,
        message: String,
    },
}
impl StreamEvent {
    pub fn is_final(&self) -> bool {
        match self {
            StreamEvent::StatusUpdate { final_, state, .. } => *final_ || state.is_terminal(),
            StreamEvent::Task(task) => task.is_terminal(),
            StreamEvent::RpcError { .. } => true,
            _ => false,
        }
    }
    pub(super) fn from_json(value: &Value) -> Option<StreamEvent> {
        // JSON-RPC envelope or bare result both accepted.
        let payload = value.get("result").unwrap_or(value);
        if let Some(error) = value.get("error").and_then(Value::as_object) {
            return Some(StreamEvent::RpcError {
                code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
                message: str_field(error, "message").unwrap_or_default().to_string(),
            });
        }
        let obj = payload.as_object()?;
        match str_field(obj, "kind") {
            Some("task") => A2aTask::from_json(payload).ok().map(StreamEvent::Task),
            Some("message") => A2aMessage::from_json(payload).map(StreamEvent::Message),
            Some("status-update") => {
                let status = obj.get("status").and_then(Value::as_object);
                Some(StreamEvent::StatusUpdate {
                    task_id: str_field(obj, "taskId").unwrap_or_default().to_string(),
                    state: status
                        .and_then(|s| str_field(s, "state"))
                        .map(TaskState::from_wire)
                        .unwrap_or_default(),
                    message: status
                        .and_then(|s| s.get("message"))
                        .and_then(A2aMessage::from_json),
                    final_: bool_field(obj, "final"),
                })
            }
            Some("artifact-update") => Some(StreamEvent::ArtifactUpdate {
                task_id: str_field(obj, "taskId").unwrap_or_default().to_string(),
                artifact: Artifact::from_json(obj.get("artifact")?)?,
                append: bool_field(obj, "append"),
                last_chunk: bool_field(obj, "lastChunk"),
            }),
            _ => {
                if obj.contains_key("status") && obj.contains_key("id") {
                    A2aTask::from_json(payload).ok().map(StreamEvent::Task)
                } else if obj.contains_key("parts") {
                    A2aMessage::from_json(payload).map(StreamEvent::Message)
                } else {
                    None
                }
            }
        }
    }
    pub(super) fn to_json(&self) -> Value {
        match self {
            StreamEvent::Task(task) => task.to_json(),
            StreamEvent::Message(message) => message.to_json(),
            StreamEvent::StatusUpdate {
                task_id,
                state,
                message,
                final_,
            } => {
                let mut status = Map::new();
                status.insert("state".into(), json!(state.wire()));
                if let Some(message) = message {
                    status.insert("message".into(), message.to_json());
                }
                json!({
                    "kind": "status-update", "taskId": task_id,
                    "status": Value::Object(status), "final": final_,
                })
            }
            StreamEvent::ArtifactUpdate {
                task_id,
                artifact,
                append,
                last_chunk,
            } => json!({
                "kind": "artifact-update", "taskId": task_id,
                "artifact": artifact.to_json(), "append": append, "lastChunk": last_chunk,
            }),
            StreamEvent::RpcError { code, message } => {
                json!({ "error": { "code": code, "message": message } })
            }
        }
    }
}
/// Incremental Server-Sent Events parser: feed arbitrary chunks,
/// get complete events. Handles comments, multi-line `data:`,
/// CRLF, and the `[DONE]` sentinel.
#[derive(Debug, Default)]
pub struct SseParser {
    pub(super) buffer: String,
    pub(super) data_lines: Vec<String>,
}
impl SseParser {
    pub fn new() -> Self {
        SseParser::default()
    }
    pub fn feed(&mut self, chunk: &str) -> Vec<StreamEvent> {
        self.buffer.push_str(chunk);
        let mut events = Vec::new();
        while let Some(newline) = self.buffer.find('\n') {
            let line: String = self.buffer.drain(..=newline).collect();
            let line = line.trim_end_matches(['\n', '\r']);
            if line.is_empty() {
                if let Some(event) = self.dispatch() {
                    events.push(event);
                }
            } else if let Some(data) = line.strip_prefix("data:") {
                self.data_lines.push(data.trim_start().to_string());
            }
            // event:/id:/retry:/comment lines carry no payload here.
        }
        events
    }
    /// Flush a trailing event with no final blank line.
    pub fn finish(&mut self) -> Vec<StreamEvent> {
        if !self.buffer.trim().is_empty() {
            let rest = std::mem::take(&mut self.buffer);
            let mut events = self.feed(&format!("{rest}\n"));
            if let Some(event) = self.dispatch() {
                events.push(event);
            }
            events
        } else {
            self.dispatch().into_iter().collect()
        }
    }
    pub(super) fn dispatch(&mut self) -> Option<StreamEvent> {
        if self.data_lines.is_empty() {
            return None;
        }
        let payload = self.data_lines.join("\n");
        self.data_lines.clear();
        if payload.trim() == "[DONE]" {
            return None;
        }
        let value: Value = serde_json::from_str(&payload).ok()?;
        StreamEvent::from_json(&value)
    }
}
/// Parse a complete SSE body in one call.
pub fn parse_sse(text: &str) -> Vec<StreamEvent> {
    let mut parser = SseParser::new();
    let mut events = parser.feed(text);
    events.extend(parser.finish());
    events
}
/// Apply one stream event to a tracked task, enforcing transitions
/// and deduping artifacts. Returns true when state changed.
pub fn apply_stream_event(
    task: &mut A2aTask,
    event: &StreamEvent,
    now_unix: i64,
) -> Result<bool, A2aError> {
    match event {
        StreamEvent::Task(incoming) => {
            if incoming.id != task.id {
                return Err(A2aError::Protocol(format!(
                    "stream task {} does not match tracked {}",
                    incoming.id, task.id
                )));
            }
            let changed =
                task.transition(incoming.state, incoming.status_message.clone(), now_unix)?;
            for artifact in &incoming.artifacts {
                task.upsert_artifact(artifact.clone(), false);
            }
            task.usage = incoming.usage;
            Ok(changed)
        }
        StreamEvent::StatusUpdate {
            task_id,
            state,
            message,
            ..
        } => {
            if !task_id.is_empty() && task_id != &task.id {
                return Err(A2aError::Protocol(format!(
                    "status update for {task_id}, tracking {}",
                    task.id
                )));
            }
            task.transition(*state, message.clone(), now_unix)
        }
        StreamEvent::ArtifactUpdate {
            artifact, append, ..
        } => {
            task.updated_unix = now_unix;
            Ok(task.upsert_artifact(artifact.clone(), *append))
        }
        StreamEvent::Message(message) => {
            task.history.push(message.clone());
            task.updated_unix = now_unix;
            Ok(true)
        }
        StreamEvent::RpcError { code, message } => Err(A2aError::JsonRpc {
            code: *code,
            message: message.clone(),
        }),
    }
}

// ---------------------------------------------------------------------
// UE-391: task streaming event reducer
// ---------------------------------------------------------------------
/// Folded view of one task's event stream: the state both surfaces
/// render while a delegation runs. `progress_percent` is a high-water
/// mark — it never moves backwards, even when events arrive out of
/// order or a task pauses for input after making progress.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskStreamReport {
    pub task_id: String,
    pub state: TaskState,
    pub progress_percent: u8,
    pub events_applied: usize,
    pub duplicates_ignored: usize,
    pub out_of_order_ignored: usize,
    pub foreign_ignored: usize,
    pub artifact_count: usize,
    pub artifact_chunks: usize,
    pub needs_input: bool,
    pub terminal: bool,
    pub last_error: Option<String>,
}
impl TaskStreamReport {
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "task {} [{}] {}% artifacts={} chunks={} applied={} duplicates={} out-of-order={} foreign={}",
            self.task_id,
            self.state.wire(),
            self.progress_percent,
            self.artifact_count,
            self.artifact_chunks,
            self.events_applied,
            self.duplicates_ignored,
            self.out_of_order_ignored,
            self.foreign_ignored,
        )];
        if self.needs_input {
            lines.push("  waiting: input required from delegator".to_string());
        }
        if let Some(error) = &self.last_error {
            lines.push(format!("  stream error (task not failed by it): {error}"));
        }
        lines
    }
}

/// Reducer that folds a `message/stream` event sequence into one
/// tracked task, tolerating the realities of SSE delivery: exact
/// duplicates (deduped by canonical-JSON fingerprint), out-of-order
/// status updates (a regression — e.g. `submitted` after `working`,
/// or anything non-terminal after a terminal state — is ignored and
/// counted, never applied), events for other tasks (ignored), and
/// artifact chunks arriving in any order relative to status. Unlike
/// [`apply_stream_event`] this never errors mid-stream: a bad event
/// is counted in the report, so one malformed frame cannot kill the
/// fold. `working` after `input-required`/`auth-required` is a legal
/// resume, not a regression.
#[derive(Debug, Clone)]
pub struct TaskStreamReducer {
    pub(super) task: A2aTask,
    pub(super) seen: Vec<String>,
    pub(super) progress_percent: u8,
    pub(super) events_applied: usize,
    pub(super) duplicates_ignored: usize,
    pub(super) out_of_order_ignored: usize,
    pub(super) foreign_ignored: usize,
    pub(super) artifact_chunks: usize,
    pub(super) last_error: Option<String>,
}
impl TaskStreamReducer {
    pub fn new(task: A2aTask) -> Self {
        let mut reducer = TaskStreamReducer {
            task,
            seen: Vec::new(),
            progress_percent: 0,
            events_applied: 0,
            duplicates_ignored: 0,
            out_of_order_ignored: 0,
            foreign_ignored: 0,
            artifact_chunks: 0,
            last_error: None,
        };
        reducer.raise_progress();
        reducer
    }
    pub fn task(&self) -> &A2aTask {
        &self.task
    }
    pub fn into_task(self) -> A2aTask {
        self.task
    }
    pub fn progress_percent(&self) -> u8 {
        self.progress_percent
    }
    pub fn report(&self) -> TaskStreamReport {
        TaskStreamReport {
            task_id: self.task.id.clone(),
            state: self.task.state,
            progress_percent: self.progress_percent,
            events_applied: self.events_applied,
            duplicates_ignored: self.duplicates_ignored,
            out_of_order_ignored: self.out_of_order_ignored,
            foreign_ignored: self.foreign_ignored,
            artifact_count: self.task.artifacts.len(),
            artifact_chunks: self.artifact_chunks,
            needs_input: self.task.state.needs_input(),
            terminal: self.task.is_terminal(),
            last_error: self.last_error.clone(),
        }
    }
    /// Fold a whole batch, returning the report after the last event.
    pub fn fold(&mut self, events: &[StreamEvent], now_unix: i64) -> TaskStreamReport {
        for event in events {
            self.ingest(event, now_unix);
        }
        self.report()
    }
    /// Ingest one event. Returns `true` when it changed the folded
    /// state; duplicates, regressions, and foreign events return
    /// `false` and are counted in [`TaskStreamReducer::report`].
    pub fn ingest(&mut self, event: &StreamEvent, now_unix: i64) -> bool {
        let fingerprint = event.to_json().to_string();
        if self.seen.contains(&fingerprint) {
            self.duplicates_ignored += 1;
            return false;
        }
        self.seen.push(fingerprint);
        let applied = match event {
            StreamEvent::Task(incoming) => {
                if incoming.id != self.task.id {
                    self.foreign_ignored += 1;
                    return false;
                }
                let mut changed = self.apply_state(incoming.state, incoming.status_message.clone());
                for artifact in &incoming.artifacts {
                    if self.task.upsert_artifact(artifact.clone(), false) {
                        self.artifact_chunks += 1;
                        changed = true;
                    }
                }
                // Usage only ever grows; a stale snapshot must not
                // rewind the meter the budget gate reads.
                let merged = Usage {
                    tokens: self.task.usage.tokens.max(incoming.usage.tokens),
                    cost_cents: self.task.usage.cost_cents.max(incoming.usage.cost_cents),
                    tool_calls: self.task.usage.tool_calls.max(incoming.usage.tool_calls),
                };
                if merged != self.task.usage {
                    self.task.usage = merged;
                    changed = true;
                }
                changed
            }
            StreamEvent::StatusUpdate {
                task_id,
                state,
                message,
                ..
            } => {
                if !task_id.is_empty() && task_id != &self.task.id {
                    self.foreign_ignored += 1;
                    return false;
                }
                self.apply_state(*state, message.clone())
            }
            StreamEvent::ArtifactUpdate {
                task_id,
                artifact,
                append,
                ..
            } => {
                if !task_id.is_empty() && task_id != &self.task.id {
                    self.foreign_ignored += 1;
                    return false;
                }
                // Artifact data is accepted even after a terminal
                // status (final chunk racing the completion frame);
                // only status regressions are out-of-order.
                let changed = self.task.upsert_artifact(artifact.clone(), *append);
                if changed {
                    self.artifact_chunks += 1;
                }
                changed
            }
            StreamEvent::Message(message) => {
                if let Some(task_id) = &message.task_id {
                    if !task_id.is_empty() && task_id != &self.task.id {
                        self.foreign_ignored += 1;
                        return false;
                    }
                }
                self.task.history.push(message.clone());
                true
            }
            StreamEvent::RpcError { code, message } => {
                // A stream-level error is evidence, not a verdict:
                // the task keeps its last known state.
                self.last_error = Some(format!("json-rpc {code}: {message}"));
                false
            }
        };
        if applied {
            self.events_applied += 1;
            self.task.updated_unix = now_unix;
            self.raise_progress();
        }
        applied
    }
    /// Apply a status if it is a legal forward move (or same-state
    /// refresh). Regressions and post-terminal flips are counted as
    /// out-of-order and dropped.
    pub(super) fn apply_state(&mut self, next: TaskState, message: Option<A2aMessage>) -> bool {
        if next == TaskState::Unknown {
            self.out_of_order_ignored += 1;
            return false;
        }
        if self.task.state.is_terminal() && next != self.task.state {
            self.out_of_order_ignored += 1;
            return false;
        }
        if !self.task.state.can_transition_to(next) {
            self.out_of_order_ignored += 1;
            return false;
        }
        let changed = self.task.state != next;
        self.task.state = next;
        if message.is_some() {
            self.task.status_message = message;
        }
        changed
    }
    /// Monotonic progress: state floor plus artifact evidence while
    /// working; only `completed` reaches 100 — a failed/canceled task
    /// reports how far it actually got.
    pub(super) fn raise_progress(&mut self) {
        let floor = match self.task.state {
            TaskState::Submitted => 5,
            TaskState::AuthRequired => 10,
            TaskState::Working => 20,
            TaskState::InputRequired => 40,
            TaskState::Completed => 100,
            TaskState::Failed | TaskState::Canceled | TaskState::Rejected => self.progress_percent,
            TaskState::Unknown => 0,
        };
        let artifact_bonus = if self.task.state == TaskState::Working {
            (self.artifact_chunks.saturating_mul(10)).min(70) as u8
        } else {
            0
        };
        let candidate = floor.saturating_add(artifact_bonus).min(100);
        self.progress_percent = self.progress_percent.max(candidate);
        if self.task.state == TaskState::Completed {
            self.progress_percent = 100;
        }
    }
}
/// One-call fold: reduce `events` over `task`, returning both.
pub fn reduce_task_stream(
    task: A2aTask,
    events: &[StreamEvent],
    now_unix: i64,
) -> (A2aTask, TaskStreamReport) {
    let mut reducer = TaskStreamReducer::new(task);
    let report = reducer.fold(events, now_unix);
    (reducer.into_task(), report)
}


#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn sse_parser_incremental_and_streaming_submit() {
        let body = ": keepalive\n\
            data: {\"jsonrpc\":\"2.0\",\"result\":{\"kind\":\"task\",\"id\":\"task-9\",\"contextId\":\"ctx\",\"status\":{\"state\":\"working\"},\"artifacts\":[],\"history\":[]}}\n\n\
            data: {\"jsonrpc\":\"2.0\",\"result\":{\"kind\":\"artifact-update\",\"taskId\":\"task-9\",\"artifact\":{\"artifactId\":\"a1\",\"name\":\"out\",\"parts\":[{\"kind\":\"text\",\"text\":\"chunk\"}]},\"append\":false,\"lastChunk\":true}}\n\n\
            data: {\"jsonrpc\":\"2.0\",\"result\":{\"kind\":\"status-update\",\"taskId\":\"task-9\",\"status\":{\"state\":\"completed\"},\"final\":true}}\n\n\
            data: [DONE]\n\n";
        let mut parser = SseParser::new();
        let mut events = Vec::new();
        for chunk in body.as_bytes().chunks(17) {
            events.extend(parser.feed(std::str::from_utf8(chunk).expect("utf8 chunk")));
        }
        events.extend(parser.finish());
        assert_eq!(events.len(), 3);
        assert!(events[2].is_final());
        assert_eq!(parse_sse(body).len(), 3);
        let (transport, _calls) = FakeTransport::new(vec![(200, body.to_string())]);
        let mut client = A2aClient::with_transport("https://peer.example/a2a", Box::new(transport));
        let (task, streamed) = client
            .submit_streaming(
                A2aMessage::text("m1", MessageRole::User, "go"),
                Some(&contract()),
                1_000,
            )
            .expect("stream");
        assert_eq!(task.state, TaskState::Completed);
        assert_eq!(task.artifacts[0].text_content(), "chunk");
        assert_eq!(streamed.len(), 3);
    }

    fn status(state: TaskState) -> StreamEvent {
        StreamEvent::StatusUpdate {
            task_id: "t1".into(),
            state,
            message: None,
            final_: state.is_terminal(),
        }
    }

    #[test]
    fn reducer_tolerates_duplicates_out_of_order_and_foreign_events() {
        let chunk = StreamEvent::ArtifactUpdate {
            task_id: "t1".into(),
            artifact: Artifact::text("a1", "out", "hello"),
            append: false,
            last_chunk: false,
        };
        let foreign = StreamEvent::StatusUpdate {
            task_id: "other".into(),
            state: TaskState::Completed,
            message: None,
            final_: true,
        };
        let events = vec![
            status(TaskState::Working),
            status(TaskState::Submitted), // regression: ignored
            chunk.clone(),
            chunk, // duplicate: ignored
            status(TaskState::InputRequired),
            status(TaskState::Working), // legal resume
            foreign,
            status(TaskState::Completed),
            status(TaskState::Working), // post-terminal: ignored
        ];
        let (task, report) = reduce_task_stream(A2aTask::new("t1", "ctx", 100), &events, 200);
        assert_eq!(task.state, TaskState::Completed);
        assert_eq!(task.artifacts.len(), 1);
        assert_eq!(report.progress_percent, 100);
        assert_eq!(report.duplicates_ignored, 1);
        assert_eq!(report.out_of_order_ignored, 2);
        assert_eq!(report.foreign_ignored, 1);
        assert!(report.terminal && !report.needs_input);
        assert!(report.lines()[0].contains("100%"));
    }

    #[test]
    fn reducer_progress_is_monotonic_and_failure_is_not_100() {
        let mut reducer = TaskStreamReducer::new(A2aTask::new("t1", "ctx", 0));
        reducer.ingest(&status(TaskState::Working), 1);
        let working_pct = reducer.progress_percent();
        reducer.ingest(&status(TaskState::InputRequired), 2);
        assert!(reducer.progress_percent() >= working_pct);
        assert!(reducer.report().needs_input);
        reducer.ingest(&status(TaskState::Failed), 3);
        assert!(reducer.progress_percent() < 100);
        // Stream error records evidence without failing the task.
        let mut reducer = TaskStreamReducer::new(A2aTask::new("t1", "ctx", 0));
        reducer.ingest(&status(TaskState::Working), 1);
        assert!(!reducer.ingest(
            &StreamEvent::RpcError {
                code: -32000,
                message: "boom".into()
            },
            2
        ));
        assert_eq!(reducer.task().state, TaskState::Working);
        assert!(reducer.report().last_error.is_some());
    }
}

// ---------- Round 40: incremental streaming body + push delivery ----------

/// Consume an SSE body incrementally from any buffered reader: each
/// event is handed to `on_event` as soon as its blank line arrives,
/// never waiting for the full body. Returns events delivered; stops
/// early when `on_event` returns false. This is the socket-level
/// path `submit_streaming`'s whole-body parse cannot provide.
pub fn stream_events_from_reader<R: std::io::BufRead>(
    reader: R,
    on_event: &mut dyn FnMut(&StreamEvent) -> bool,
) -> Result<usize, A2aError> {
    let mut parser = SseParser::new();
    let mut delivered = 0usize;
    for line in reader.lines() {
        let line = line.map_err(|e| A2aError::Transport(format!("stream read: {e}")))?;
        for event in parser.feed(&format!("{line}\n")) {
            delivered += 1;
            if !on_event(&event) {
                return Ok(delivered);
            }
        }
    }
    for event in parser.finish() {
        delivered += 1;
        if !on_event(&event) {
            break;
        }
    }
    Ok(delivered)
}

/// Push-notification target a peer registered for a task (A2A
/// `pushNotificationConfig`): webhook URL plus optional bearer token
/// (held in memory, never rendered).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushNotificationConfig {
    pub url: String,
    pub token: Option<String>,
}

impl PushNotificationConfig {
    pub fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            url: v.get("url")?.as_str()?.to_string(),
            token: v.get("token").and_then(Value::as_str).map(str::to_string),
        })
    }
    /// Deliver one stream event to the webhook through the transport
    /// seam (real HTTP in production). Non-2xx is a typed error.
    pub fn deliver(
        &self,
        transport: &dyn A2aTransport,
        event: &StreamEvent,
    ) -> Result<(), A2aError> {
        let mut headers = vec![("Content-Type".into(), "application/json".into())];
        if let Some(token) = &self.token {
            headers.push(("Authorization".into(), format!("Bearer {token}")));
        }
        let body = json!({ "jsonrpc": "2.0", "result": event.to_json() }).to_string();
        let (status, resp) = transport.request("POST", &self.url, &headers, &body)?;
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(A2aError::Http { status, body: resp })
        }
    }
}

#[cfg(test)]
mod incremental_push_tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn reader_streaming_is_incremental_and_push_delivers() {
        let body = "data: {\"jsonrpc\":\"2.0\",\"result\":{\"kind\":\"status-update\",\"taskId\":\"t1\",\"status\":{\"state\":\"working\"},\"final\":false}}\n\n\
                    data: {\"jsonrpc\":\"2.0\",\"result\":{\"kind\":\"status-update\",\"taskId\":\"t1\",\"status\":{\"state\":\"completed\"},\"final\":true}}\n\n";
        let mut seen = Vec::new();
        let n = stream_events_from_reader(std::io::Cursor::new(body), &mut |e| {
            seen.push(e.is_final());
            true
        })
        .unwrap();
        assert_eq!((n, seen), (2, vec![false, true]));

        struct Capture(Rc<RefCell<Vec<(String, Vec<(String, String)>)>>>);
        impl A2aTransport for Capture {
            fn request(
                &self,
                _m: &str,
                url: &str,
                headers: &[(String, String)],
                _b: &str,
            ) -> Result<(u16, String), A2aError> {
                self.0.borrow_mut().push((url.into(), headers.to_vec()));
                Ok((204, String::new()))
            }
        }
        let calls = Rc::new(RefCell::new(Vec::new()));
        let cfg = PushNotificationConfig::from_json(
            &json!({ "url": "https://peer.example/hook", "token": "sekret" }),
        )
        .unwrap();
        cfg.deliver(
            &Capture(calls.clone()),
            &StreamEvent::StatusUpdate {
                task_id: "t1".into(),
                state: TaskState::Completed,
                message: None,
                final_: true,
            },
        )
        .unwrap();
        let calls = calls.borrow();
        assert_eq!(calls[0].0, "https://peer.example/hook");
        assert!(calls[0]
            .1
            .iter()
            .any(|(k, v)| k == "Authorization" && v == "Bearer sekret"));
    }
}
