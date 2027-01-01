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
#![allow(unused_imports)]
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

mod card;
mod message;
mod task;
mod contract;
mod transport;
mod client;
mod server;

pub use card::*;
pub use message::*;
pub use task::*;
pub use contract::*;
pub use transport::*;
pub use client::*;
pub use server::*;
use message::{parts_from_json, parts_to_json};
use client::{parse_task_or_message};
use server::{rpc_result, rpc_error};

#[cfg(test)]
use std::cell::RefCell;
#[cfg(test)]
use std::collections::VecDeque;
#[cfg(test)]
use std::rc::Rc;
#[cfg(test)]
/// Scripted transport: queued (status, body) replies, recorded calls.
struct FakeTransport {
    replies: RefCell<VecDeque<(u16, String)>>,
    calls: Rc<RefCell<Vec<(String, String, String)>>>,
}
#[cfg(test)]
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
#[cfg(test)]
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
#[cfg(test)]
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
#[cfg(test)]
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
