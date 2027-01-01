//! Messages, parts, artifacts, and provenance.
#[allow(unused_imports)]
use super::*;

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
    pub(super) fn from_json(value: &Value) -> Option<Part> {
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
    pub(super) fn to_json(&self) -> Value {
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
pub(super) fn parts_from_json(value: Option<&Value>) -> Vec<Part> {
    value
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Part::from_json).collect())
        .unwrap_or_default()
}
pub(super) fn parts_to_json(parts: &[Part]) -> Value {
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
    pub(super) fn from_wire(wire: &str) -> MessageRole {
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
    pub(super) fn from_json(value: &Value) -> Option<A2aMessage> {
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
    pub(super) fn to_json(&self) -> Value {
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
    pub(super) fn to_json(&self) -> Value {
        json!({
            "agentId": self.agent_id, "taskId": self.task_id,
            "contractId": self.contract_id, "createdUnix": self.created_unix,
            "contentHash": self.content_hash, "source": self.source,
        })
    }
    pub(super) fn from_json(value: &Value) -> Option<ArtifactProvenance> {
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
    pub(super) fn from_json(value: &Value) -> Option<Artifact> {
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
    pub(super) fn to_json(&self) -> Value {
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
