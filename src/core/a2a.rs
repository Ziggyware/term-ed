//! A2A (Agent2Agent) protocol: discovery, task lifecycle client,
//! delegation-contract enforcement, and a transport-agnostic server
//! handler, shared by TUI and desktop.
//!
//! Wire shape follows the A2A specification: Agent Cards at
//! `/.well-known/agent-card.json`, JSON-RPC 2.0 methods
//! `message/send`, `message/stream`, `tasks/get`, `tasks/cancel`,
//! task states `submitted|working|input-required|completed|failed|
//! canceled|rejected|auth-required`, message parts and artifacts.
//! term-ed's delegation terms (acceptance criteria, budgets,
//! deadline, idempotency key, subdelegation depth, approval flag)
//! ride in message/task metadata under `term-ed/delegation`, so a
//! plain A2A peer still sees a valid task while a term-ed peer
//! enforces the contract deterministically.
//!
//! Honest scope: the client performs real HTTP through
//! [`super::http_client::execute`] (ureq, 30s cap, 2MiB body cap).
//! Streaming is parsed incrementally by [`SseParser`] but the HTTP
//! transport reads the full SSE body before returning events —
//! there is no socket-level incremental delivery yet. The server
//! side is pure request/response functions ([`A2aServer::handle_http`],
//! [`A2aServer::handle_jsonrpc`]) ready to mount on a transport;
//! no listener is wired into the app in this packet. Time is
//! caller-supplied unix seconds, matching `agent_roster`.
use super::agent_roster::{AgentRole, ExternalAgentEntry, ExternalRoster, Roster};
use super::http_client::{HttpRequest, execute as http_execute};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::fmt;

/// A2A protocol version this implementation speaks.
pub const PROTOCOL_VERSION: &str = "0.3.0";
/// Metadata key carrying term-ed delegation terms on the wire.
pub const DELEGATION_METADATA_KEY: &str = "term-ed/delegation";
/// Metadata key carrying artifact provenance on the wire.
pub const PROVENANCE_METADATA_KEY: &str = "term-ed/provenance";
/// Well-known discovery path (current spec) and its legacy alias.
pub const AGENT_CARD_PATH: &str = "/.well-known/agent-card.json";
pub const LEGACY_AGENT_CARD_PATH: &str = "/.well-known/agent.json";
// JSON-RPC error codes: standard range plus A2A's -32001..-32007.
pub const ERR_PARSE: i64 = -32700;
pub const ERR_INVALID_REQUEST: i64 = -32600;
pub const ERR_METHOD_NOT_FOUND: i64 = -32601;
pub const ERR_INVALID_PARAMS: i64 = -32602;
pub const ERR_TASK_NOT_FOUND: i64 = -32001;
pub const ERR_TASK_NOT_CANCELABLE: i64 = -32002;
pub const ERR_UNSUPPORTED_OPERATION: i64 = -32004;
/// term-ed extension: peer protocol major version is incompatible.
pub const ERR_SCHEMA_VERSION_MISMATCH: i64 = -32010;
/// term-ed extension: delegation contract refused the work.
pub const ERR_CONTRACT_VIOLATION: i64 = -32011;

/// Every way an A2A operation can fail, typed so callers can react
/// (retry transport, surface approval, stop on budget) without
/// string matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum A2aError {
    Transport(String),
    Http {
        status: u16,
        body: String,
    },
    JsonRpc {
        code: i64,
        message: String,
    },
    Protocol(String),
    SchemaVersionMismatch {
        expected: String,
        found: String,
    },
    ContractViolation(String),
    BudgetExhausted {
        dimension: &'static str,
        used: u64,
        cap: u64,
    },
    DeadlineExceeded {
        deadline_unix: i64,
        now_unix: i64,
    },
    DepthExceeded {
        depth: u32,
        max_depth: u32,
    },
    ApprovalRequired {
        contract_id: String,
    },
    EvidenceMissing {
        criteria: Vec<String>,
    },
    UnknownTask(String),
    InvalidTransition {
        task_id: String,
        from: String,
        to: String,
    },
    AuthRequired(String),
}
impl fmt::Display for A2aError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            A2aError::Transport(msg) => write!(f, "A2A transport failure: {msg}"),
            A2aError::Http { status, body } => {
                write!(f, "A2A HTTP {status}: {}", truncate(body, 200))
            }
            A2aError::JsonRpc { code, message } => {
                write!(f, "A2A JSON-RPC error {code}: {message}")
            }
            A2aError::Protocol(msg) => write!(f, "A2A protocol error: {msg}"),
            A2aError::SchemaVersionMismatch { expected, found } => {
                write!(
                    f,
                    "A2A schema version mismatch: speak {expected}, peer declares {found}"
                )
            }
            A2aError::ContractViolation(msg) => write!(f, "delegation contract violation: {msg}"),
            A2aError::BudgetExhausted {
                dimension,
                used,
                cap,
            } => {
                write!(
                    f,
                    "budget exhausted: {dimension} used {used} over cap {cap}"
                )
            }
            A2aError::DeadlineExceeded {
                deadline_unix,
                now_unix,
            } => {
                write!(f, "deadline {deadline_unix} exceeded at {now_unix}")
            }
            A2aError::DepthExceeded { depth, max_depth } => {
                write!(f, "subdelegation depth {depth} exceeds limit {max_depth}")
            }
            A2aError::ApprovalRequired { contract_id } => {
                write!(
                    f,
                    "contract {contract_id} requires approval before delegation"
                )
            }
            A2aError::EvidenceMissing { criteria } => {
                write!(
                    f,
                    "evidence missing for acceptance criteria: {}",
                    criteria.join(", ")
                )
            }
            A2aError::UnknownTask(id) => write!(f, "unknown A2A task: {id}"),
            A2aError::InvalidTransition { task_id, from, to } => {
                write!(f, "task {task_id}: invalid state transition {from} -> {to}")
            }
            A2aError::AuthRequired(msg) => write!(f, "A2A authentication required: {msg}"),
        }
    }
}
impl std::error::Error for A2aError {}
fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let cut: String = text.chars().take(max_chars).collect();
        format!("{cut}…")
    }
}
/// FNV-1a 64-bit: stable content hashing / id derivation with no
/// extra dependency. Not cryptographic; provenance, not security.
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
pub fn content_hash(text: &str) -> String {
    format!("{:016x}", fnv1a64(text.as_bytes()))
}
/// Deterministic id from a seed (idempotency key / content) and a
/// caller counter, so retries of the same logical work collide
/// instead of duplicating.
pub fn make_id(prefix: &str, seed: &str, counter: u64) -> String {
    format!("{prefix}-{:016x}-{counter}", fnv1a64(seed.as_bytes()))
}
fn str_field<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get(key).and_then(Value::as_str)
}
fn str_vec(obj: &Map<String, Value>, key: &str) -> Vec<String> {
    obj.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}
fn bool_field(obj: &Map<String, Value>, key: &str) -> bool {
    obj.get(key).and_then(Value::as_bool).unwrap_or(false)
}
// ---------------------------------------------------------------------
// Agent Card + discovery
// ---------------------------------------------------------------------
/// One advertised skill on an Agent Card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentSkill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub examples: Vec<String>,
    pub input_modes: Vec<String>,
    pub output_modes: Vec<String>,
}
impl AgentSkill {
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        AgentSkill {
            id: id.into(),
            name: name.into(),
            description: description.into(),
            ..AgentSkill::default()
        }
    }
    pub fn with_tags(mut self, tags: Vec<String>) -> Self {
        self.tags = tags;
        self
    }
    fn from_json(value: &Value) -> Option<AgentSkill> {
        let obj = value.as_object()?;
        Some(AgentSkill {
            id: str_field(obj, "id")?.to_string(),
            name: str_field(obj, "name").unwrap_or_default().to_string(),
            description: str_field(obj, "description")
                .unwrap_or_default()
                .to_string(),
            tags: str_vec(obj, "tags"),
            examples: str_vec(obj, "examples"),
            input_modes: str_vec(obj, "inputModes"),
            output_modes: str_vec(obj, "outputModes"),
        })
    }
    fn to_json(&self) -> Value {
        json!({
            "id": self.id, "name": self.name, "description": self.description,
            "tags": self.tags, "examples": self.examples,
            "inputModes": self.input_modes, "outputModes": self.output_modes,
        })
    }
}
/// Card capabilities block.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AgentCapabilities {
    pub streaming: bool,
    pub push_notifications: bool,
    pub state_transition_history: bool,
}
/// One declared security scheme, kept generic: enough to know what
/// credential to attach, without pretending to run OAuth flows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuthScheme {
    pub name: String,
    pub kind: String,
    pub scheme: String,
    pub bearer_format: String,
    pub description: String,
}
impl AuthScheme {
    pub fn is_bearer(&self) -> bool {
        self.kind.eq_ignore_ascii_case("http") && self.scheme.eq_ignore_ascii_case("bearer")
    }
    pub fn is_api_key(&self) -> bool {
        self.kind.eq_ignore_ascii_case("apiKey")
    }
}
/// An A2A Agent Card: identity, endpoint, capabilities, skills, auth.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentCard {
    pub name: String,
    pub description: String,
    pub url: String,
    pub version: String,
    pub protocol_version: String,
    pub provider_organization: String,
    pub documentation_url: String,
    pub capabilities: AgentCapabilities,
    pub default_input_modes: Vec<String>,
    pub default_output_modes: Vec<String>,
    pub skills: Vec<AgentSkill>,
    pub auth_schemes: Vec<AuthScheme>,
    pub supports_authenticated_extended_card: bool,
}
impl AgentCard {
    /// Tolerant parse: unknown fields ignored, missing optional
    /// fields defaulted; name + endpoint are mandatory. Accepts
    /// both the classic `url` and `supportedInterfaces[0].url`.
    pub fn from_json(value: &Value) -> Result<AgentCard, A2aError> {
        let obj = value
            .as_object()
            .ok_or_else(|| A2aError::Protocol("agent card is not a JSON object".into()))?;
        let name = str_field(obj, "name")
            .unwrap_or_default()
            .trim()
            .to_string();
        if name.is_empty() {
            return Err(A2aError::Protocol("agent card has no name".into()));
        }
        let mut url = str_field(obj, "url").unwrap_or_default().trim().to_string();
        if url.is_empty() {
            if let Some(interfaces) = obj.get("supportedInterfaces").and_then(Value::as_array) {
                for interface in interfaces {
                    if let Some(found) = interface.get("url").and_then(Value::as_str) {
                        url = found.trim().to_string();
                        break;
                    }
                }
            }
        }
        if url.is_empty() {
            return Err(A2aError::Protocol(format!(
                "agent card {name:?} has no endpoint url"
            )));
        }
        let caps = obj.get("capabilities").and_then(Value::as_object);
        let capabilities = AgentCapabilities {
            streaming: caps.map(|c| bool_field(c, "streaming")).unwrap_or(false),
            push_notifications: caps
                .map(|c| bool_field(c, "pushNotifications"))
                .unwrap_or(false),
            state_transition_history: caps
                .map(|c| bool_field(c, "stateTransitionHistory"))
                .unwrap_or(false),
        };
        let skills = obj
            .get("skills")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(AgentSkill::from_json).collect())
            .unwrap_or_default();
        let mut auth_schemes = Vec::new();
        if let Some(schemes) = obj.get("securitySchemes").and_then(Value::as_object) {
            for (scheme_name, scheme_value) in schemes {
                if let Some(scheme_obj) = scheme_value.as_object() {
                    auth_schemes.push(AuthScheme {
                        name: scheme_name.clone(),
                        kind: str_field(scheme_obj, "type")
                            .unwrap_or_default()
                            .to_string(),
                        scheme: str_field(scheme_obj, "scheme")
                            .unwrap_or_default()
                            .to_string(),
                        bearer_format: str_field(scheme_obj, "bearerFormat")
                            .unwrap_or_default()
                            .to_string(),
                        description: str_field(scheme_obj, "description")
                            .unwrap_or_default()
                            .to_string(),
                    });
                }
            }
        }
        auth_schemes.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(AgentCard {
            name,
            description: str_field(obj, "description")
                .unwrap_or_default()
                .to_string(),
            url,
            version: str_field(obj, "version").unwrap_or_default().to_string(),
            protocol_version: str_field(obj, "protocolVersion")
                .unwrap_or_default()
                .to_string(),
            provider_organization: obj
                .get("provider")
                .and_then(|p| p.get("organization"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            documentation_url: str_field(obj, "documentationUrl")
                .unwrap_or_default()
                .to_string(),
            capabilities,
            default_input_modes: str_vec(obj, "defaultInputModes"),
            default_output_modes: str_vec(obj, "defaultOutputModes"),
            skills,
            auth_schemes,
            supports_authenticated_extended_card: bool_field(
                obj,
                "supportsAuthenticatedExtendedCard",
            ),
        })
    }
    pub fn from_json_text(text: &str) -> Result<AgentCard, A2aError> {
        let value: Value = serde_json::from_str(text)
            .map_err(|e| A2aError::Protocol(format!("agent card is not valid JSON: {e}")))?;
        AgentCard::from_json(&value)
    }
    pub fn to_json(&self) -> Value {
        let mut schemes = Map::new();
        for scheme in &self.auth_schemes {
            schemes.insert(
                scheme.name.clone(),
                json!({
                    "type": scheme.kind, "scheme": scheme.scheme,
                    "bearerFormat": scheme.bearer_format,
                    "description": scheme.description,
                }),
            );
        }
        json!({
            "name": self.name,
            "description": self.description,
            "url": self.url,
            "version": self.version,
            "protocolVersion": self.protocol_version,
            "provider": { "organization": self.provider_organization },
            "documentationUrl": self.documentation_url,
            "capabilities": {
                "streaming": self.capabilities.streaming,
                "pushNotifications": self.capabilities.push_notifications,
                "stateTransitionHistory": self.capabilities.state_transition_history,
            },
            "defaultInputModes": self.default_input_modes,
            "defaultOutputModes": self.default_output_modes,
            "skills": self.skills.iter().map(AgentSkill::to_json).collect::<Vec<_>>(),
            "securitySchemes": Value::Object(schemes),
            "supportsAuthenticatedExtendedCard": self.supports_authenticated_extended_card,
        })
    }
    pub fn skill_ids(&self) -> Vec<String> {
        self.skills.iter().map(|s| s.id.clone()).collect()
    }
    /// All capability tags across skills, deduplicated, sorted.
    pub fn capability_tags(&self) -> Vec<String> {
        let mut tags: Vec<String> = Vec::new();
        for skill in &self.skills {
            for tag in &skill.tags {
                if !tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                    tags.push(tag.clone());
                }
            }
        }
        tags.sort();
        tags
    }
    pub fn has_skill(&self, skill: &str) -> bool {
        self.skills.iter().any(|s| {
            s.id.eq_ignore_ascii_case(skill) || s.tags.iter().any(|t| t.eq_ignore_ascii_case(skill))
        })
    }
    pub fn requires_auth(&self) -> bool {
        !self.auth_schemes.is_empty()
    }
    /// Protocol compatibility: same major version. An undeclared
    /// version is tolerated (early peers omitted it); a different
    /// major is a hard schema mismatch, never a silent downgrade.
    pub fn check_compatible(&self) -> Result<(), A2aError> {
        if self.protocol_version.trim().is_empty() {
            return Ok(());
        }
        let major = |version: &str| {
            version
                .trim()
                .trim_start_matches('v')
                .split('.')
                .next()
                .unwrap_or("")
                .to_string()
        };
        if major(&self.protocol_version) == major(PROTOCOL_VERSION) {
            Ok(())
        } else {
            Err(A2aError::SchemaVersionMismatch {
                expected: PROTOCOL_VERSION.to_string(),
                found: self.protocol_version.clone(),
            })
        }
    }
    /// Stable roster id derived from endpoint + name.
    pub fn roster_id(&self) -> String {
        let slug: String = self
            .name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let slug = slug.trim_matches('-');
        format!(
            "a2a-{}-{:08x}",
            if slug.is_empty() { "agent" } else { slug },
            fnv1a64(self.url.as_bytes()) as u32
        )
    }
    pub fn summary_line(&self) -> String {
        format!(
            "{} v{} (protocol {}) at {} skills=[{}] streaming={} auth={}",
            self.name,
            if self.version.is_empty() {
                "?"
            } else {
                &self.version
            },
            if self.protocol_version.is_empty() {
                "undeclared"
            } else {
                &self.protocol_version
            },
            self.url,
            self.skill_ids().join(","),
            self.capabilities.streaming,
            if self.requires_auth() {
                "required"
            } else {
                "none"
            },
        )
    }
}
/// Discovery URL for a base (origin or full card URL both accepted).
pub fn discovery_url(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    if base.ends_with(AGENT_CARD_PATH) || base.ends_with(LEGACY_AGENT_CARD_PATH) {
        base.to_string()
    } else {
        format!("{base}{AGENT_CARD_PATH}")
    }
}
/// term-ed's own Agent Card for `endpoint`, advertising the editor
/// agent skills both surfaces actually provide.
pub fn term_ed_agent_card(endpoint: &str, version: &str) -> AgentCard {
    let skill = |id: &str, name: &str, description: &str, tags: &[&str]| {
        let mut skill = AgentSkill::new(id, name, description)
            .with_tags(tags.iter().map(|t| t.to_string()).collect());
        skill.input_modes = vec!["text/plain".into(), "application/json".into()];
        skill.output_modes = vec!["text/plain".into(), "application/json".into()];
        skill
    };
    AgentCard {
        name: "term-ed".to_string(),
        description: "Ultra-modern terminal/desktop editor agent: code editing, review, \
                      testing and research under explicit delegation contracts."
            .to_string(),
        url: endpoint.trim().trim_end_matches('/').to_string(),
        version: version.to_string(),
        protocol_version: PROTOCOL_VERSION.to_string(),
        provider_organization: "term-ed".to_string(),
        documentation_url: String::new(),
        capabilities: AgentCapabilities {
            streaming: true,
            push_notifications: false,
            state_transition_history: true,
        },
        default_input_modes: vec!["text/plain".into(), "application/json".into()],
        default_output_modes: vec!["text/plain".into(), "application/json".into()],
        skills: vec![
            skill(
                "code-edit",
                "Code editing",
                "Edit and refactor code inside an agreed scope",
                &["code", "edit", "refactor"],
            ),
            skill(
                "code-review",
                "Code review",
                "Adversarial review of a diff with severity findings",
                &["code", "review", "verify"],
            ),
            skill(
                "test-verify",
                "Test and verify",
                "Run builds/tests and report evidence",
                &["test", "verify", "build"],
            ),
            skill(
                "research",
                "Research",
                "Search and summarize code and docs",
                &["search", "read", "summarize"],
            ),
            skill(
                "delegate",
                "Delegation",
                "Accept contracted subtasks and subdelegate within depth/budget limits",
                &["delegate", "coordinate"],
            ),
        ],
        auth_schemes: Vec::new(),
        supports_authenticated_extended_card: false,
    }
}
// ---------------------------------------------------------------------
// Messages, parts, artifacts, provenance
// ---------------------------------------------------------------------
/// One message/artifact part (A2A `kind`: text | data | file).
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    Data(Value),
    File {
        uri: String,
        name: String,
        mime_type: String,
    },
}
impl Part {
    pub fn text(text: impl Into<String>) -> Part {
        Part::Text(text.into())
    }
    fn from_json(value: &Value) -> Option<Part> {
        let obj = value.as_object()?;
        match str_field(obj, "kind") {
            Some("text") => Some(Part::Text(
                str_field(obj, "text").unwrap_or_default().to_string(),
            )),
            Some("data") => Some(Part::Data(obj.get("data").cloned().unwrap_or(Value::Null))),
            Some("file") => {
                let file = obj.get("file").and_then(Value::as_object);
                Some(Part::File {
                    uri: file
                        .and_then(|f| str_field(f, "uri"))
                        .unwrap_or_default()
                        .to_string(),
                    name: file
                        .and_then(|f| str_field(f, "name"))
                        .unwrap_or_default()
                        .to_string(),
                    mime_type: file
                        .and_then(|f| str_field(f, "mimeType"))
                        .unwrap_or_default()
                        .to_string(),
                })
            }
            // Tolerant: bare {"text": ...} from loose peers.
            _ => str_field(obj, "text").map(|text| Part::Text(text.to_string())),
        }
    }
    fn to_json(&self) -> Value {
        match self {
            Part::Text(text) => json!({ "kind": "text", "text": text }),
            Part::Data(data) => json!({ "kind": "data", "data": data }),
            Part::File {
                uri,
                name,
                mime_type,
            } => json!({
                "kind": "file",
                "file": { "uri": uri, "name": name, "mimeType": mime_type },
            }),
        }
    }
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Part::Text(text) => Some(text),
            _ => None,
        }
    }
}
fn parts_from_json(value: Option<&Value>) -> Vec<Part> {
    value
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Part::from_json).collect())
        .unwrap_or_default()
}
fn parts_to_json(parts: &[Part]) -> Value {
    Value::Array(parts.iter().map(Part::to_json).collect())
}
/// Message author role on the wire (`user` = delegator side).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MessageRole {
    #[default]
    User,
    Agent,
}
impl MessageRole {
    pub fn wire(self) -> &'static str {
        match self {
            MessageRole::User => "user",
            MessageRole::Agent => "agent",
        }
    }
    fn from_wire(wire: &str) -> MessageRole {
        if wire.eq_ignore_ascii_case("agent") {
            MessageRole::Agent
        } else {
            MessageRole::User
        }
    }
}
/// One A2A message. Delegation terms travel in `metadata`.
#[derive(Debug, Clone, PartialEq)]
pub struct A2aMessage {
    pub message_id: String,
    pub role: MessageRole,
    pub parts: Vec<Part>,
    pub task_id: Option<String>,
    pub context_id: Option<String>,
    pub reference_task_ids: Vec<String>,
    pub metadata: Map<String, Value>,
}
impl A2aMessage {
    pub fn text(message_id: impl Into<String>, role: MessageRole, text: impl Into<String>) -> Self {
        A2aMessage {
            message_id: message_id.into(),
            role,
            parts: vec![Part::text(text)],
            task_id: None,
            context_id: None,
            reference_task_ids: Vec::new(),
            metadata: Map::new(),
        }
    }
    pub fn text_content(&self) -> String {
        self.parts
            .iter()
            .filter_map(Part::as_text)
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn from_json(value: &Value) -> Option<A2aMessage> {
        let obj = value.as_object()?;
        Some(A2aMessage {
            message_id: str_field(obj, "messageId").unwrap_or_default().to_string(),
            role: MessageRole::from_wire(str_field(obj, "role").unwrap_or("user")),
            parts: parts_from_json(obj.get("parts")),
            task_id: str_field(obj, "taskId").map(str::to_string),
            context_id: str_field(obj, "contextId").map(str::to_string),
            reference_task_ids: str_vec(obj, "referenceTaskIds"),
            metadata: obj
                .get("metadata")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
        })
    }
    fn to_json(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("kind".into(), json!("message"));
        obj.insert("messageId".into(), json!(self.message_id));
        obj.insert("role".into(), json!(self.role.wire()));
        obj.insert("parts".into(), parts_to_json(&self.parts));
        if let Some(task_id) = &self.task_id {
            obj.insert("taskId".into(), json!(task_id));
        }
        if let Some(context_id) = &self.context_id {
            obj.insert("contextId".into(), json!(context_id));
        }
        if !self.reference_task_ids.is_empty() {
            obj.insert("referenceTaskIds".into(), json!(self.reference_task_ids));
        }
        if !self.metadata.is_empty() {
            obj.insert("metadata".into(), Value::Object(self.metadata.clone()));
        }
        Value::Object(obj)
    }
}
/// Where an artifact came from: who produced it, under which task
/// and contract, when, and a content hash so duplicate delivery and
/// tampering-by-replay are detectable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArtifactProvenance {
    pub agent_id: String,
    pub task_id: String,
    pub contract_id: String,
    pub created_unix: i64,
    pub content_hash: String,
    pub source: String,
}
impl ArtifactProvenance {
    fn to_json(&self) -> Value {
        json!({
            "agentId": self.agent_id, "taskId": self.task_id,
            "contractId": self.contract_id, "createdUnix": self.created_unix,
            "contentHash": self.content_hash, "source": self.source,
        })
    }
    fn from_json(value: &Value) -> Option<ArtifactProvenance> {
        let obj = value.as_object()?;
        Some(ArtifactProvenance {
            agent_id: str_field(obj, "agentId").unwrap_or_default().to_string(),
            task_id: str_field(obj, "taskId").unwrap_or_default().to_string(),
            contract_id: str_field(obj, "contractId").unwrap_or_default().to_string(),
            created_unix: obj.get("createdUnix").and_then(Value::as_i64).unwrap_or(0),
            content_hash: str_field(obj, "contentHash")
                .unwrap_or_default()
                .to_string(),
            source: str_field(obj, "source").unwrap_or_default().to_string(),
        })
    }
}
/// A task artifact (deliverable) with provenance.
#[derive(Debug, Clone, PartialEq)]
pub struct Artifact {
    pub artifact_id: String,
    pub name: String,
    pub description: String,
    pub parts: Vec<Part>,
    pub provenance: Option<ArtifactProvenance>,
    pub metadata: Map<String, Value>,
}
impl Artifact {
    pub fn text(
        artifact_id: impl Into<String>,
        name: impl Into<String>,
        text: impl Into<String>,
    ) -> Self {
        Artifact {
            artifact_id: artifact_id.into(),
            name: name.into(),
            description: String::new(),
            parts: vec![Part::text(text)],
            provenance: None,
            metadata: Map::new(),
        }
    }
    /// Stamp provenance, hashing the canonical parts JSON.
    pub fn stamp_provenance(
        mut self,
        agent_id: &str,
        task_id: &str,
        contract_id: &str,
        now_unix: i64,
        source: &str,
    ) -> Self {
        let canonical = parts_to_json(&self.parts).to_string();
        self.provenance = Some(ArtifactProvenance {
            agent_id: agent_id.to_string(),
            task_id: task_id.to_string(),
            contract_id: contract_id.to_string(),
            created_unix: now_unix,
            content_hash: content_hash(&canonical),
            source: source.to_string(),
        });
        self
    }
    /// True when stamped provenance still matches the parts.
    pub fn provenance_intact(&self) -> bool {
        match &self.provenance {
            Some(provenance) => {
                provenance.content_hash == content_hash(&parts_to_json(&self.parts).to_string())
            }
            None => false,
        }
    }
    pub fn text_content(&self) -> String {
        self.parts
            .iter()
            .filter_map(Part::as_text)
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn from_json(value: &Value) -> Option<Artifact> {
        let obj = value.as_object()?;
        let metadata = obj
            .get("metadata")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let provenance = metadata
            .get(PROVENANCE_METADATA_KEY)
            .and_then(ArtifactProvenance::from_json);
        Some(Artifact {
            artifact_id: str_field(obj, "artifactId").unwrap_or_default().to_string(),
            name: str_field(obj, "name").unwrap_or_default().to_string(),
            description: str_field(obj, "description")
                .unwrap_or_default()
                .to_string(),
            parts: parts_from_json(obj.get("parts")),
            provenance,
            metadata,
        })
    }
    fn to_json(&self) -> Value {
        let mut metadata = self.metadata.clone();
        if let Some(provenance) = &self.provenance {
            metadata.insert(PROVENANCE_METADATA_KEY.into(), provenance.to_json());
        }
        let mut obj = Map::new();
        obj.insert("artifactId".into(), json!(self.artifact_id));
        obj.insert("name".into(), json!(self.name));
        obj.insert("description".into(), json!(self.description));
        obj.insert("parts".into(), parts_to_json(&self.parts));
        if !metadata.is_empty() {
            obj.insert("metadata".into(), Value::Object(metadata));
        }
        Value::Object(obj)
    }
}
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
    fn to_json(self) -> Value {
        json!({ "tokens": self.tokens, "costCents": self.cost_cents, "toolCalls": self.tool_calls })
    }
    fn from_json(value: &Value) -> Usage {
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
    fn from_json(value: &Value) -> Result<A2aTask, A2aError> {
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
    fn to_json(&self) -> Value {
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
    fn to_json(&self) -> Value {
        json!({
            "id": self.id, "description": self.description,
            "evidenceKind": self.evidence_kind, "required": self.required,
        })
    }
    fn from_json(value: &Value) -> Option<AcceptanceCriterion> {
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
    fn from_json(value: &Value) -> Option<StreamEvent> {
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
    fn to_json(&self) -> Value {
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
    buffer: String,
    data_lines: Vec<String>,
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
    fn dispatch(&mut self) -> Option<StreamEvent> {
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
// Client
// ---------------------------------------------------------------------
/// A2A client for one peer endpoint. Tracks submitted tasks by id
/// and by idempotency key (duplicate submission returns the
/// existing task without another wire call), parent/child links
/// for cancellation propagation, and the discovered card.
pub struct A2aClient {
    endpoint: String,
    auth_header: Option<(String, String)>,
    transport: Box<dyn A2aTransport>,
    card: Option<AgentCard>,
    next_rpc_id: u64,
    tasks: HashMap<String, A2aTask>,
    task_by_idempotency: HashMap<String, String>,
    children: HashMap<String, Vec<String>>,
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
    fn headers(&self, accept: &str) -> Vec<(String, String)> {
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
    fn rpc(&mut self, method: &str, params: Value) -> Result<Value, A2aError> {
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
    fn register(&mut self, task: A2aTask, contract: Option<&DelegationContract>) -> A2aTask {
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
fn parse_task_or_message(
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
pub trait TaskHandler {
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
/// A2A server state: card, tasks, idempotency index, parent/child
/// links. Mount via [`A2aServer::handle_http`] on any transport;
/// no socket listener lives here (honest partial, by design).
pub struct A2aServer {
    card: AgentCard,
    handler: Box<dyn TaskHandler>,
    tasks: HashMap<String, A2aTask>,
    task_by_idempotency: HashMap<String, String>,
    children: HashMap<String, Vec<String>>,
    counter: u64,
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
    fn handle_message_send(&mut self, id: Value, params: &Value, now_unix: i64) -> Value {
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
        let outcome = self.handler.handle(&request, now_unix);
        self.apply_outcome(&mut task, outcome, contract.as_ref(), now_unix);
        let rendered = task.to_json();
        self.tasks.insert(task_id, task);
        rpc_result(id, rendered)
    }
    fn apply_outcome(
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
    fn handle_tasks_get(&self, id: Value, params: &Value) -> Value {
        let Some(task_id) = params.get("id").and_then(Value::as_str) else {
            return rpc_error(id, ERR_INVALID_PARAMS, "params.id is required");
        };
        match self.tasks.get(task_id) {
            Some(task) => rpc_result(id, task.to_json()),
            None => rpc_error(id, ERR_TASK_NOT_FOUND, &format!("task {task_id} not found")),
        }
    }
    fn handle_tasks_cancel(&mut self, id: Value, params: &Value, now_unix: i64) -> Value {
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
        match self.tasks.get(&task_id) {
            Some(task) => rpc_result(id, task.to_json()),
            None => rpc_error(id, ERR_TASK_NOT_FOUND, &format!("task {task_id} not found")),
        }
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
fn rpc_result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}
fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0", "id": id,
        "error": { "code": code, "message": message },
    })
}
// ---------------------------------------------------------------------
// Roster integration
// ---------------------------------------------------------------------
/// Mirror a discovered card into the external roster (capability
/// tags + skill ids for routing) and the delegation roster.
/// Returns the roster agent id.
pub fn register_card(
    card: &AgentCard,
    external: &mut ExternalRoster,
    roster: &mut Roster,
    parent: Option<&str>,
    latency_ms: Option<u64>,
    now_unix: i64,
) -> Result<String, A2aError> {
    card.check_compatible()?;
    let agent_id = card.roster_id();
    let mut entry = ExternalAgentEntry::new(agent_id.clone(), card.name.clone(), card.url.clone())
        .with_role(AgentRole::Researcher)
        .with_tags(card.capability_tags())
        .with_skills(card.skill_ids());
    entry.protocol_version = card.protocol_version.clone();
    external
        .upsert(entry)
        .map_err(|e| A2aError::Protocol(e.to_string()))?;
    if let Some(stored) = external.get_mut(&agent_id) {
        stored.record_probe(true, latency_ms, now_unix);
    }
    external
        .sync_into_roster(roster, parent)
        .map_err(|e| A2aError::Protocol(e.to_string()))?;
    Ok(agent_id)
}
/// Route a skill to the best external agent (health, then latency).
pub fn route_by_skill<'a>(
    external: &'a ExternalRoster,
    skill: &str,
) -> Option<&'a ExternalAgentEntry> {
    external.route(skill)
}
/// Discover a peer over HTTP and register it in both rosters in one
/// call; the surface-facing entry point for "add A2A agent by URL".
pub fn discover_and_register(
    base_url: &str,
    bearer_token: Option<&str>,
    external: &mut ExternalRoster,
    roster: &mut Roster,
    parent: Option<&str>,
    now_unix: i64,
) -> Result<(AgentCard, String), A2aError> {
    let mut client = A2aClient::new_http(base_url);
    if let Some(token) = bearer_token {
        client = client.with_bearer_token(token);
    }
    let card = client.discover()?;
    let agent_id = register_card(&card, external, roster, parent, None, now_unix)?;
    Ok((card, agent_id))
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;
    /// Scripted transport: queued (status, body) replies, recorded calls.
    struct FakeTransport {
        replies: RefCell<VecDeque<(u16, String)>>,
        calls: Rc<RefCell<Vec<(String, String, String)>>>,
    }
    impl FakeTransport {
        fn new(replies: Vec<(u16, String)>) -> (Self, Rc<RefCell<Vec<(String, String, String)>>>) {
            let calls = Rc::new(RefCell::new(Vec::new()));
            (
                FakeTransport {
                    replies: RefCell::new(replies.into()),
                    calls: calls.clone(),
                },
                calls,
            )
        }
    }
    impl A2aTransport for FakeTransport {
        fn request(
            &self,
            method: &str,
            url: &str,
            _headers: &[(String, String)],
            body: &str,
        ) -> Result<(u16, String), A2aError> {
            self.calls
                .borrow_mut()
                .push((method.to_string(), url.to_string(), body.to_string()));
            self.replies
                .borrow_mut()
                .pop_front()
                .ok_or_else(|| A2aError::Transport("no scripted reply".into()))
        }
    }
    fn peer_card_json(protocol: &str) -> String {
        json!({
            "name": "Review Bot", "description": "reviews diffs",
            "url": "https://review.example/a2a", "version": "1.2.0",
            "protocolVersion": protocol,
            "capabilities": { "streaming": true, "pushNotifications": false },
            "defaultInputModes": ["text/plain"],
            "defaultOutputModes": ["text/plain"],
            "skills": [{
                "id": "code-review", "name": "Review", "description": "diff review",
                "tags": ["code", "review"], "examples": ["review this diff"],
            }],
            "securitySchemes": {
                "bearer": { "type": "http", "scheme": "bearer", "bearerFormat": "JWT" }
            },
        })
        .to_string()
    }
    fn contract() -> DelegationContract {
        DelegationContract::new("c1", "root", "peer", "idem-1")
            .with_criteria(vec![
                AcceptanceCriterion::new("tests-green", "tests pass", "test-report"),
                AcceptanceCriterion::new("docs", "docs updated", "diff").optional(),
            ])
            .with_budgets(10_000, 500, 20)
            .with_deadline(2_000)
            .with_max_depth(2)
    }
    #[test]
    fn card_parse_generate_discovery_and_compat() {
        let card = AgentCard::from_json_text(&peer_card_json("0.3.0")).expect("card");
        assert_eq!(card.name, "Review Bot");
        assert!(card.capabilities.streaming && card.requires_auth());
        assert!(card.auth_schemes[0].is_bearer());
        assert!(card.has_skill("CODE-REVIEW") && card.has_skill("review"));
        assert_eq!(
            card.capability_tags(),
            vec!["code".to_string(), "review".to_string()]
        );
        card.check_compatible().expect("compatible");
        let future = AgentCard::from_json_text(&peer_card_json("2.0.0")).expect("future card");
        assert!(matches!(
            future.check_compatible(),
            Err(A2aError::SchemaVersionMismatch { .. })
        ));
        assert!(AgentCard::from_json_text("{}").is_err());
        assert!(AgentCard::from_json_text("not json").is_err());
        assert_eq!(
            discovery_url("https://x.example/"),
            "https://x.example/.well-known/agent-card.json"
        );
        assert_eq!(
            discovery_url("https://x.example/.well-known/agent-card.json"),
            "https://x.example/.well-known/agent-card.json"
        );
        let own = term_ed_agent_card("https://me.example/a2a/", "0.1.0");
        assert_eq!(own.url, "https://me.example/a2a");
        assert!(own.has_skill("code-edit") && own.capabilities.streaming);
        let round_tripped = AgentCard::from_json(&own.to_json()).expect("round-trip");
        assert_eq!(round_tripped.skill_ids(), own.skill_ids());
        assert!(own.summary_line().contains("term-ed"));
    }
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
    fn roster_registration_and_skill_routing() {
        let card = AgentCard::from_json_text(&peer_card_json("0.3.0")).expect("card");
        let mut external = ExternalRoster::new();
        let mut roster = Roster::new();
        roster
            .add(super::super::agent_roster::AgentNode::new(
                "root",
                "Root",
                AgentRole::Root,
            ))
            .expect("root");
        let agent_id = register_card(
            &card,
            &mut external,
            &mut roster,
            Some("root"),
            Some(120),
            1_000,
        )
        .expect("register");
        assert!(agent_id.starts_with("a2a-review-bot-"));
        assert!(roster.contains(&agent_id));
        let routed = route_by_skill(&external, "code-review").expect("route");
        assert_eq!(routed.agent_id, agent_id);
        assert_eq!(routed.latency_ms, Some(120));
        assert!(route_by_skill(&external, "vision").is_none());
        let node = roster.get(&agent_id).expect("node");
        assert_eq!(node.parent.as_deref(), Some("root"));
        assert!(node.permissions.contains(&"review".to_string()));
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
    task: A2aTask,
    seen: Vec<String>,
    progress_percent: u8,
    events_applied: usize,
    duplicates_ignored: usize,
    out_of_order_ignored: usize,
    foreign_ignored: usize,
    artifact_chunks: usize,
    last_error: Option<String>,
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
    fn apply_state(&mut self, next: TaskState, message: Option<A2aMessage>) -> bool {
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
    fn raise_progress(&mut self) {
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
mod ue391_392_tests {
    use super::*;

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
