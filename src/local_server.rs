//! On-device ONNX inference server lifecycle.
//!
//! termed embeds a Python server (`local_inference/onnx_server.py` plus its
//! `local_inference/memory_hacks.py` platform layer)
//! that serves an OpenAI-compatible `/v1` API from an ONNX model via ONNX
//! Runtime. This module materializes it into the user config directory and,
//! when the local endpoint is on loopback and not yet serving, starts it
//! with the system Python and waits for `/healthz`. A server that is already
//! running (for example from a previous termed session) is reused; a stale
//! one from an older termed version is asked to shut down first.
//!
//! The server is deliberately not tied to termed's lifetime: it keeps
//! running after termed exits so the next launch reuses it. Stop it with
//! `POST /admin/shutdown` or `pkill -f onnx_server.py`.

use std::io::Read;
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

/// Must match `__version__` in `local_inference/onnx_server.py`.
pub const SERVER_VERSION: &str = "2.1.1";
const SERVER_SOURCE: &str = include_str!("../local_inference/onnx_server.py");
const MEMORY_HACKS_SOURCE: &str = include_str!("../local_inference/memory_hacks.py");
/// Model downloaded on first use when none is configured: a code-tuned
/// 0.5B instruct model with native tool-call formatting. The precision
/// policy picks the weight variant (int8 on CPU, q4f16 on GPU).
pub const DEFAULT_MODEL: &str = "onnx-community/Qwen2.5-Coder-0.5B-Instruct";

/// FNV-1a 64-bit hash, hex. The Python server computes the same hash over
/// the exact `--config-json` string it was started with and reports it in
/// `/healthz`, so a settings change restarts the server instead of silently
/// running with stale runtime options.
pub fn config_hash(config_json: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in config_json.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Serialize the runtime configuration exactly as the server receives it.
pub fn config_json(onnx: &crate::config::OnnxConfig) -> String {
    serde_json::to_string(onnx).unwrap_or_else(|_| "{}".into())
}

/// The embedding model to load alongside chat: the configured one, or the
/// built-in default encoder. Embeddings are always on — document retrieval
/// is a core path, not an opt-in extra.
pub fn embedding_model_for(configured: &str) -> String {
    let configured = configured.trim();
    if configured.is_empty() {
        crate::embeddings::DEFAULT_EMBEDDING_MODEL.into()
    } else {
        configured.into()
    }
}

/// True when a model id names a known embedding-only encoder family
/// (BGE, E5, MiniLM, Nomic/Mxbai/Snowflake embed, GTE, Granite
/// Embedding, EmbeddingGemma, …). Such a model has no chat head:
/// loading it as the chat model makes generation hang or fail
/// obscurely instead of answering. Matching is on the id's final path
/// segment, lowercased; rerankers (cross-encoders) are not embedding
/// models and never match. Deliberately conservative — an unknown id
/// is allowed through.
pub fn embedding_only_model(model: &str) -> bool {
    let id = model.trim().to_ascii_lowercase();
    if id.is_empty() || id.contains("rerank") {
        return false;
    }
    let base = id.rsplit('/').next().unwrap_or(&id);
    const NEEDLES: &[&str] = &[
        "bge-",
        "mxbai",
        "arctic-embed",
        "e5-",
        "nomic-embed",
        "granite-embedding",
        "embeddinggemma",
        "gte-",
        "minilm",
        "jina-embeddings",
        "text-embedding",
        "-embedding",
        "embedding-",
        "-embed-",
        "-embed",
        "embed-",
    ];
    id.starts_with("sentence-transformers/")
        || NEEDLES.iter().any(|needle| base.contains(needle))
}

/// True when a model id names a known chat/instruct family (Qwen,
/// Llama, Mistral, Gemma, Phi, DeepSeek, …). Used to catch the
/// reverse mix-up: a chat model configured as the embedding model,
/// which loads a decoder where an encoder is expected. Embedding
/// families win ties (EmbeddingGemma is an encoder, not a Gemma chat
/// model). Unknown ids return false.
pub fn chat_only_model(model: &str) -> bool {
    if embedding_only_model(model) {
        return false;
    }
    let id = model.trim().to_ascii_lowercase();
    if id.is_empty() {
        return false;
    }
    let base = id.rsplit('/').next().unwrap_or(&id);
    const NEEDLES: &[&str] = &[
        "qwen",
        "llama",
        "mistral",
        "mixtral",
        "gemma",
        "phi-",
        "deepseek",
        "starcoder",
        "smollm",
        "command-r",
        "falcon",
        "internlm",
        "vicuna",
        "wizardlm",
        "hermes",
        "dolphin",
        "granite-",
        "-instruct",
        "-chat",
        "chat-",
    ];
    NEEDLES.iter().any(|needle| base.contains(needle))
}

/// Fail fast on the classic model-role mix-up instead of waiting for a
/// first token that can never arrive. Empty ids mean "use the
/// default" and always pass; unknown ids pass. Never swaps models
/// silently — the message names the setting and the fix.
pub fn check_model_roles(chat_model: &str, embedding_model: &str) -> Result<(), String> {
    let chat = chat_model.trim();
    if embedding_only_model(chat) {
        return Err(format!(
            "Chat model \"{chat}\" is an embedding-only model — it cannot \
             generate text, so the agent would wait forever for a first \
             token. Set Settings → Model to a chat/instruct model (empty \
             uses the default {DEFAULT_MODEL}), and put \"{chat}\" in \
             Settings → Embedding model if you meant it for retrieval."
        ));
    }
    let embedding = embedding_model.trim();
    if chat_only_model(embedding) {
        return Err(format!(
            "Embedding model \"{embedding}\" is a chat/instruct model — \
             retrieval needs an encoder. Set Settings → Embedding model \
             to an embedding model (empty uses the default {}), and put \
             \"{embedding}\" in Settings → Model if you meant it for chat.",
            crate::embeddings::DEFAULT_EMBEDDING_MODEL
        ));
    }
    Ok(())
}
/// First run downloads the model from the network; allow generous time.
const READY_TIMEOUT: Duration = Duration::from_secs(300);
const POLL_INTERVAL: Duration = Duration::from_millis(250);
/// How often a still-loading server reports progress to the agent panel.
const PROGRESS_INTERVAL: Duration = Duration::from_secs(20);

pub fn script_path() -> PathBuf {
    crate::config::config_dir().join("onnx_server.py")
}

pub fn log_path() -> PathBuf {
    crate::config::config_dir().join("onnx-server.log")
}

fn python() -> String {
    python_with("")
}

/// Interpreter resolution: `TERMED_PYTHON` overrides the persisted
/// `agent.python_command`, which overrides the platform default.
fn python_with(configured: &str) -> String {
    if let Ok(p) = std::env::var("TERMED_PYTHON")
        && !p.trim().is_empty()
    {
        return p;
    }
    if !configured.trim().is_empty() {
        return configured.trim().to_string();
    }
    if cfg!(windows) {
        "python".into()
    } else {
        "python3".into()
    }
}

/// Write the embedded server next to the user settings, replacing it when
/// termed was upgraded and the embedded copy changed.
fn materialize() -> Result<PathBuf, String> {
    let path = script_path();
    let parent = path.parent().ok_or("User settings path has no parent")?;
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    if current != SERVER_SOURCE {
        std::fs::write(&path, SERVER_SOURCE)
            .map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
    }
    // The server imports memory_hacks from its own directory.
    let hacks_path = parent.join("memory_hacks.py");
    let current = std::fs::read_to_string(&hacks_path).unwrap_or_default();
    if current != MEMORY_HACKS_SOURCE {
        std::fs::write(&hacks_path, MEMORY_HACKS_SOURCE)
            .map_err(|e| format!("Cannot write {}: {e}", hacks_path.display()))?;
    }
    Ok(path)
}

/// `(host, port)` for a loopback `http://` endpoint with an explicit port.
/// Anything else (remote host, HTTPS, no port) is never auto-started.
fn loopback_host_port(endpoint: &str) -> Option<(String, u16)> {
    let authority = endpoint
        .strip_prefix("http://")?
        .split('/')
        .next()
        .unwrap_or("");
    let (host, port) = authority.rsplit_once(':')?;
    let port: u16 = port.parse().ok()?;
    let host = host.trim_matches(['[', ']']);
    if matches!(host, "127.0.0.1" | "localhost" | "::1") {
        Some((host.to_string(), port))
    } else {
        None
    }
}

/// Parsed `/healthz` body. The server answers 503 while loading or after
/// a failed load, so the body is parsed regardless of status.
fn health(http: &ureq::Agent, endpoint: &str) -> Option<Value> {
    let response = http
        .get(format!("{endpoint}/healthz"))
        .config()
        .timeout_per_call(Some(Duration::from_secs(2)))
        .build()
        .call()
        .ok()?;
    let mut text = String::new();
    response
        .into_body()
        .into_reader()
        .take(64 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    serde_json::from_str(&text).ok()
}

/// Health/status probe used by the agent's `local_inference` tool: reads the
/// server's `/healthz` body without starting (or waiting on) anything.
/// Returns `None` when nothing is answering on the endpoint.
pub fn probe(http: &ureq::Agent, endpoint: &str) -> Option<serde_json::Value> {
    health(http, endpoint)
}

/// True when a `/healthz` body has the shape our server reports. A foreign
/// app squatting on the port (another chat UI, a dev server) answers with
/// HTML, a 501, or unrelated JSON — never this shape.
fn is_our_health(info: &Value) -> bool {
    matches!(
        info.get("status").and_then(Value::as_str),
        Some("ok" | "loading" | "failed")
    ) && (info.get("version").is_some() || info.get("model").is_some())
}

/// What is answering on a loopback endpoint.
#[derive(Debug, PartialEq, Eq)]
enum Occupant {
    /// Nothing accepts TCP connections: safe to spawn our server here.
    Free,
    /// Our ONNX server (any version/state).
    Ours,
    /// A foreign OpenAI-compatible server (`/v1/models` shaped like
    /// OpenAI's): usable as-is, never spawn over it or shift away.
    OpenAiCompatible,
    /// Something else owns the port and cannot serve inference.
    Foreign,
}

fn tcp_connects(host: &str, port: u16) -> bool {
    let Ok(mut addrs) = (host, port).to_socket_addrs() else {
        return false;
    };
    addrs.any(|addr| {
        TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok()
    })
}

fn port_bindable(host: &str, port: u16) -> bool {
    // Binding then dropping races another process grabbing the port, but
    // the spawn + wait_ready path reports that honestly if it happens.
    TcpListener::bind((host, port)).is_ok()
}

fn occupant(http: &ureq::Agent, endpoint: &str) -> Occupant {
    if let Some(info) = health(http, endpoint) {
        if is_our_health(&info) {
            return Occupant::Ours;
        }
        // JSON, but not our shape: could still be an OpenAI-compatible
        // server whose /healthz means something else.
        return if running_model(http, endpoint).is_some() {
            Occupant::OpenAiCompatible
        } else {
            Occupant::Foreign
        };
    }
    let Some((host, port)) = loopback_host_port(endpoint) else {
        return Occupant::Free;
    };
    if !tcp_connects(&host, port) {
        return Occupant::Free;
    }
    // Something accepts connections but /healthz is not our JSON (HTML,
    // 501, …). An OpenAI-compatible server still lists models.
    if running_model(http, endpoint).is_some() {
        Occupant::OpenAiCompatible
    } else {
        Occupant::Foreign
    }
}

/// Session-wide resolved-endpoint override, set when the configured
/// loopback port was occupied by a foreign app and our server started on
/// a shifted port instead. Keyed by the configured endpoint so chat,
/// embeddings and retrieval all resolve to the same shifted endpoint
/// (single source of truth) without rewriting the user's settings.
fn resolved_override() -> &'static Mutex<Option<(String, String)>> {
    static OVERRIDE: OnceLock<Mutex<Option<(String, String)>>> = OnceLock::new();
    OVERRIDE.get_or_init(|| Mutex::new(None))
}

pub fn resolved_endpoint(configured: &str) -> Option<String> {
    let guard = resolved_override().lock().unwrap_or_else(|e| e.into_inner());
    match &*guard {
        Some((from, to)) if from == configured => Some(to.clone()),
        _ => None,
    }
}

fn set_resolved_override(configured: &str, resolved: &str) {
    let mut guard = resolved_override().lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some((configured.to_string(), resolved.to_string()));
}

/// Endpoint string with the port replaced, preserving host and path.
fn endpoint_with_port(endpoint: &str, port: u16) -> Option<String> {
    let (host, _) = loopback_host_port(endpoint)?;
    let path = endpoint
        .strip_prefix("http://")?
        .split_once('/')
        .map(|(_, path)| format!("/{path}"))
        .unwrap_or_else(|| "/v1".into());
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host
    };
    Some(format!("http://{host}:{port}{path}"))
}

/// First port in `port+1..=port+10` that is free or already runs our
/// server (a shifted server from an earlier session is reused).
fn shifted_port(http: &ureq::Agent, endpoint: &str) -> Option<u16> {
    let (host, port) = loopback_host_port(endpoint)?;
    (1..=10u16).find_map(|offset| {
        let candidate = port.checked_add(offset)?;
        let candidate_endpoint = endpoint_with_port(endpoint, candidate)?;
        match occupant(http, &candidate_endpoint) {
            Occupant::Free if port_bindable(&host, candidate) => Some(candidate),
            Occupant::Ours => Some(candidate),
            _ => None,
        }
    })
}

/// One-line summary of the per-hack status the server reports in the
/// `memory_hacks` object of its `/healthz` body, e.g.
/// `memory hacks: lock_weights=on, large_pages=skipped, ...`.
/// Each hack reports `{requested, effective, detail}`; only the known
/// hack keys are rendered (the object also carries config/platform
/// metadata). `None` when the server reports nothing (older server, or
/// hacks not yet applied), so callers can omit the line.
pub fn memory_hacks_summary(info: &Value) -> Option<String> {
    const HACKS: [&str; 11] = [
        "lock_weights",
        "large_pages",
        "mmap_weights",
        "shared_memory_ipc",
        "p_core_pinning",
        "priority_boost",
        "timer_resolution",
        "numa_aware",
        "gpu_pinned_memory",
        "prefetch",
        "protect_index_and_cache",
    ];
    let hacks = info.get("memory_hacks")?.as_object()?;
    let parts: Vec<String> = HACKS
        .iter()
        .filter_map(|name| {
            let fields = hacks.get(*name)?.as_object()?;
            let requested = fields.get("requested").and_then(Value::as_bool).unwrap_or(false);
            let effective = fields.get("effective").and_then(Value::as_bool).unwrap_or(false);
            let detail = fields.get("detail").and_then(Value::as_str).unwrap_or("");
            let state = if effective {
                "on"
            } else if !requested {
                "off"
            } else if detail.contains("skipped") {
                "skipped"
            } else {
                "unavailable"
            };
            Some(format!("{name}={state}"))
        })
        .collect();
    if parts.is_empty() {
        return None;
    }
    Some(format!("memory hacks: {}", parts.join(", ")))
}

/// Port of a loopback `http://` endpoint, for `--local-serve`.
pub fn endpoint_port(endpoint: &str) -> Option<u16> {
    loopback_host_port(endpoint).map(|(_, port)| port)
}

fn ready_error(info: &Value) -> Option<String> {
    info.get("error")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// The model id advertised by `/v1/models`, without a trailing `/v1` some
/// servers append to their own base URL.
fn advertised_model(list: &Value) -> Option<String> {
    let id = list
        .get("data")?
        .as_array()?
        .first()?
        .get("id")?
        .as_str()?
        .trim()
        .trim_end_matches('/');
    let id = id.strip_suffix("/v1").unwrap_or(id);
    (!id.is_empty()).then(|| id.to_string())
}

/// `POST /admin/shutdown`, used to retire a server from another termed
/// version (or a failed load) before starting the embedded one.
fn shutdown(http: &ureq::Agent, endpoint: &str) {
    let mut urls = vec![format!("{endpoint}/admin/shutdown")];
    if let Some(root) = endpoint.strip_suffix("/v1") {
        // Older 1.0.0 servers only routed `/admin/shutdown` at the root.
        urls.push(format!("{root}/admin/shutdown"));
    }
    for url in urls {
        let _ = http
            .post(url)
            .config()
            .timeout_per_call(Some(Duration::from_secs(2)))
            .build()
            // Bodyless POST: `RequestBuilder<WithBody>` has `send`, not `call`
            // (ureq 3.x). An empty JSON object keeps the request simple; the
            // server ignores the body for this route.
            .send("{}");
    }
}

/// Ask the running server which model it loaded.
fn running_model(http: &ureq::Agent, endpoint: &str) -> Option<String> {
    let response = http
        .get(format!("{endpoint}/models"))
        .config()
        .timeout_per_call(Some(Duration::from_secs(5)))
        .build()
        .call()
        .ok()?;
    let mut text = String::new();
    response
        .into_body()
        .into_reader()
        .take(256 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    advertised_model(&serde_json::from_str(&text).ok()?)
}

/// Poll `/healthz` until the server is ready, failed, or the timeout
/// elapses. `child` is the process we spawned, if any, for fail-fast exit.
fn wait_ready<F: Fn() -> bool, P: Fn(Duration)>(
    http: &ureq::Agent,
    endpoint: &str,
    model: &str,
    mut child: Option<std::process::Child>,
    cancelled: F,
    progress: P,
) -> Result<String, String> {
    let start = Instant::now();
    let deadline = start + READY_TIMEOUT;
    let mut last_report = Duration::ZERO;
    while Instant::now() < deadline {
        if cancelled() {
            if let Some(child) = child.as_mut() {
                // Startup is cheap to redo; a half-loaded 500 MB model is not
                // worth leaving behind on a machine that may be low on RAM.
                let _ = child.kill();
                crate::process_guard::kill_group(child);
            }
            return Err("Local ONNX startup was cancelled".into());
        }
        if let Some(child) = child.as_mut()
            && let Some(status) = child.try_wait().map_err(|e| e.to_string())?
        {
            // Only the tail matters for the hint; never load an
            // unbounded log into memory.
            let log = std::fs::File::open(log_path())
                .and_then(|mut f| {
                    use std::io::{Read, Seek, SeekFrom};
                    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
                    f.seek(SeekFrom::Start(len.saturating_sub(64 * 1024)))?;
                    let mut text = String::new();
                    f.read_to_string(&mut text)?;
                    Ok(text)
                })
                .unwrap_or_default();
            let hint = if log.contains("ModuleNotFoundError") || log.contains("No module named") {
                " ONNX Runtime is not installed for this Python: run \
                 pip install -r local_inference/requirements.txt."
            } else if log.contains("Address already in use") {
                " That port is already serving something else; set another Local \
                 ONNX endpoint (default http://127.0.0.1:8080/v1)."
            } else {
                ""
            };
            return Err(format!(
                "Local ONNX server exited with {status} while loading {model}.{hint} \
                 See {}",
                log_path().display()
            ));
        }
        if let Some(info) = health(http, endpoint) {
            if info.get("status").and_then(Value::as_str) == Some("ok") {
                return Ok(running_model(http, endpoint).unwrap_or_else(|| model.to_string()));
            }
            if let Some(error) = ready_error(&info) {
                if let Some(mut c) = child {
                    // Never leave a failed server bound to the port where it
                    // would answer 503 to every later session.
                    shutdown(http, endpoint);
                    let _ = c.kill();
                    crate::process_guard::kill_group(&c);
                    let _ = c.wait();
                }
                return Err(format!(
                    "Local ONNX server failed to load {model}: {error}. See {}",
                    log_path().display()
                ));
            }
        }
        std::thread::sleep(POLL_INTERVAL);
        // First run downloads the model from the network, which can take
        // minutes: report it, and count as activity so the turn survives.
        let elapsed = start.elapsed();
        if elapsed >= last_report + PROGRESS_INTERVAL {
            last_report = elapsed;
            progress(elapsed);
        }
    }
    Err(format!(
        "Local ONNX server did not become ready within {}s. See {}",
        READY_TIMEOUT.as_secs(),
        log_path().display()
    ))
}

/// The model to load: the chat model the worker is using, unless it is the
/// placeholder id or a remote lane alias. Remote lane ids mean nothing on
/// this machine: an `owner/name` string that is not a Hugging Face repo id
/// would be mistaken for one and fail the first-run fetch with a confusing
/// error, so they all fall back to the default local model.
pub fn model_for(model: &str) -> String {
    let model = model.trim();
    if model.is_empty()
        || model == crate::provider::LOCAL_MODEL
        || crate::config::AgentConfig::remote_model_id(model)
    {
        DEFAULT_MODEL.into()
    } else {
        model.into()
    }
}

/// A local server confirmed answering: the model id to put in requests,
/// the endpoint it actually answers on (shifted when the configured port
/// was occupied by another app), and a user-facing notice when that
/// shift happened.
pub struct Ensured {
    pub model: String,
    pub endpoint: String,
    pub notice: Option<String>,
}

impl Ensured {
    fn at(model: String, endpoint: &str) -> Self {
        Self {
            model,
            endpoint: endpoint.to_string(),
            notice: None,
        }
    }
}

/// Ensure a local ONNX server answers at `endpoint`, starting one when it
/// is a loopback endpoint and nothing is listening. When a foreign app
/// already owns the configured loopback port, the server starts on the
/// next free port instead and the resolved endpoint is remembered for
/// the session (see [`resolved_endpoint`]). `cancelled` aborts the wait
/// for a still-loading server; `progress` receives the elapsed wait
/// every [`PROGRESS_INTERVAL`] so a long first-run model download is
/// reported instead of looking like a stalled turn to the supervisor.
#[allow(clippy::too_many_arguments)]
pub fn ensure_running<F: Fn() -> bool, P: Fn(Duration)>(
    http: &ureq::Agent,
    endpoint: &str,
    model: &str,
    embedding_model: &str,
    onnx: &crate::config::OnnxConfig,
    python_command: &str,
    cancelled: F,
    progress: P,
) -> Result<Ensured, String> {
    let trimmed = model.trim();
    check_model_roles(trimmed, embedding_model)?;
    let mut model = model_for(trimmed);
    let embedding_model = embedding_model_for(embedding_model);
    let runtime_config = config_json(onnx);
    let runtime_hash = config_hash(&runtime_config);
    let explicit_model = !trimmed.is_empty() && trimmed != DEFAULT_MODEL && model == trimmed;
    let is_loopback = loopback_host_port(endpoint).is_some();
    if is_loopback {
        let _ = materialize();
        match occupant(http, endpoint) {
            Occupant::Foreign => {
                // Another app owns the configured port (it answers, but
                // not with our /healthz shape and not as an
                // OpenAI-compatible server). Talking to it fails
                // obscurely and spawning over it dies on bind, so start
                // on the next free port and remember the shift.
                let (_, configured_port) = loopback_host_port(endpoint).unwrap();
                let Some(shifted) = shifted_port(http, endpoint) else {
                    return Err(format!(
                        "Port {configured_port} is used by another app and no free \
                         port was found in {}..={}. Set agent.local_endpoint to a \
                         free loopback port (Settings → Local ONNX endpoint).",
                        configured_port + 1,
                        configured_port + 10
                    ));
                };
                let shifted_endpoint = endpoint_with_port(endpoint, shifted)
                    .expect("loopback endpoint keeps its shape with a new port");
                let mut ensured = ensure_running(
                    http,
                    &shifted_endpoint,
                    &model,
                    &embedding_model,
                    onnx,
                    python_command,
                    cancelled,
                    progress,
                )?;
                set_resolved_override(endpoint, &ensured.endpoint);
                ensured.notice = Some(format!(
                    "Port {configured_port} is used by another app; local ONNX \
                     server started on {shifted} instead."
                ));
                return Ok(ensured);
            }
            Occupant::OpenAiCompatible => {
                // The user pointed the local endpoint at their own
                // OpenAI-compatible server: use it as-is.
                let advertised = running_model(http, endpoint).unwrap_or(model);
                return Ok(Ensured::at(advertised, endpoint));
            }
            Occupant::Free | Occupant::Ours => {}
        }
    }
    if let Some(info) = health(http, endpoint).filter(is_our_health) {
        let same_version = info.get("version").and_then(Value::as_str) == Some(SERVER_VERSION);
        let wrong_model = explicit_model
            && is_loopback
            && info
                .get("model")
                .and_then(Value::as_str)
                .is_some_and(|loaded| loaded != model);
        // A server started with different runtime options (execution
        // providers, precision, threads, caches…) or a different embedding
        // model must restart: silently keeping the old configuration would
        // make settings changes appear to do nothing.
        let stale_runtime = is_loopback
            && (info.get("config_hash").and_then(Value::as_str) != Some(runtime_hash.as_str())
                || info.get("embedding_model").and_then(Value::as_str)
                    != Some(embedding_model.as_str()));
        if same_version && !wrong_model && !stale_runtime {
            if info.get("status").and_then(Value::as_str) == Some("ok") {
                return Ok(Ensured::at(
                    running_model(http, endpoint).unwrap_or(model),
                    endpoint,
                ));
            }
            if let Some(error) = ready_error(&info) {
                if !is_loopback {
                    return Err(format!(
                        "Local ONNX server failed to load {model}: {error}. See {}",
                        log_path().display()
                    ));
                }
                // A loopback server wedged in "failed" state from an earlier
                // attempt must not poison later turns: shut it down below and
                // start a fresh one.
            } else {
                // Already loading (started by another termed instance): wait
                // for it instead of spawning a second server.
                let model = wait_ready(http, endpoint, &model, None, cancelled, progress)?;
                return Ok(Ensured::at(model, endpoint));
            }
        }
        // Restarting only to apply new runtime options must not swap the
        // model out from under the user: when no explicit model was
        // requested, keep whatever the running server had loaded.
        if !explicit_model
            && let Some(loaded) = info.get("model").and_then(Value::as_str)
            && !loaded.is_empty()
        {
            model = loaded.to_string();
        }
        // A server from an older termed version, with a different model, or
        // wedged in "failed" state: ask it to stop, then start a fresh one.
        shutdown(http, endpoint);
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && health(http, endpoint).is_some() {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let Some((host, port)) = loopback_host_port(endpoint) else {
        return Err(format!(
            "Local ONNX server is not reachable at {endpoint}. Start it with: \
             python3 local_inference/onnx_server.py --model {model} \
             (see docs/local-inference.md)"
        ));
    };
    let script = materialize()?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path())
        .map_err(|e| format!("Cannot open {}: {e}", log_path().display()))?;
    let mut server_cmd = Command::new(python_with(python_command));
    server_cmd
        .arg(&script)
        .arg("--model")
        .arg(&model)
        .arg("--embedding-model")
        .arg(&embedding_model)
        .arg("--config-json")
        .arg(&runtime_config)
        .arg("--host")
        .arg(&host)
        .arg("--port")
        .arg(port.to_string())
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log);
    // Own process group (Unix) so the stop paths can take the whole tree
    // down with kill_group, not just the interpreter process.
    crate::process_guard::configure(&mut server_cmd);
    let child = server_cmd.spawn().map_err(|e| {
        format!(
            "Could not start the local ONNX server with {}: {e}. \
                 Install its dependencies first: \
                 pip install -r local_inference/requirements.txt \
                 (see docs/local-inference.md)",
            python_with(python_command)
        )
    })?;
    let model = wait_ready(http, endpoint, &model, Some(child), cancelled, progress)?;
    Ok(Ensured::at(model, endpoint))
}

/// Download (or verify) the chat and embedding models without starting the
/// server, so the first turn does not wait on a cold download. Needs only
/// Python's stdlib: ONNX Runtime is not imported for this.
pub fn prefetch(
    model: &str,
    embedding_model: &str,
    onnx: &crate::config::OnnxConfig,
    python_command: &str,
) -> Result<(), String> {
    check_model_roles(model, embedding_model)?;
    let script = materialize()?;
    // The cache is shared by every endpoint, so only the models matter here.
    eprintln!(
        "Fetching {model} and {} ...",
        embedding_model_for(embedding_model)
    );
    let status = Command::new(python_with(python_command))
        .arg(&script)
        .arg("--model")
        .arg(model_for(model))
        .arg("--embedding-model")
        .arg(embedding_model_for(embedding_model))
        .arg("--config-json")
        .arg(config_json(onnx))
        .arg("--prewarm")
        .arg("--prewarm-embeddings")
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| format!("Could not run {}: {e}", python_with(python_command)))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "Could not fetch {model}. Set HF_ENDPOINT to a mirror, or pass \
             --local-model with a directory containing model.onnx and \
             tokenizer.json (see docs/local-inference.md)."
        ))
    }
}

/// Run the embedded server in the foreground (the `--local-serve` entry
/// point), using this Python and the user's model cache.
pub fn serve_foreground(
    endpoint: &str,
    model: &str,
    embedding_model: &str,
    port: u16,
    onnx: &crate::config::OnnxConfig,
    python_command: &str,
) -> Result<(), String> {
    check_model_roles(model, embedding_model)?;
    let script = materialize()?;
    let host = loopback_host_port(endpoint)
        .map(|(host, _)| host)
        .unwrap_or_else(|| "127.0.0.1".into());
    let status = Command::new(python_with(python_command))
        .arg(&script)
        .arg("--model")
        .arg(model)
        .arg("--embedding-model")
        .arg(embedding_model_for(embedding_model))
        .arg("--config-json")
        .arg(config_json(onnx))
        .arg("--host")
        .arg(host)
        .arg("--port")
        .arg(port.to_string())
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| {
            format!(
                "Could not run the local ONNX server with {}: {e}. \
                 Install its dependencies first: \
                 pip install -r local_inference/requirements.txt",
                python()
            )
        })?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Local ONNX server exited with {status}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedding_families_are_detected_and_chat_models_are_not() {
        for id in [
            "Xenova/bge-small-en-v1.5",
            "BAAI/bge-m3",
            "intfloat/multilingual-e5-large",
            "sentence-transformers/all-MiniLM-L6-v2",
            "nomic-ai/nomic-embed-text-v1.5",
            "mixedbread-ai/mxbai-embed-large-v1",
            "Snowflake/snowflake-arctic-embed-m",
            "thenlper/gte-small",
            "ibm-granite/granite-embedding-30m-english",
            "google/embeddinggemma-300m",
            "jinaai/jina-embeddings-v3",
            "text-embedding-3-small",
        ] {
            assert!(embedding_only_model(id), "{id} should be embedding-only");
            assert!(!chat_only_model(id), "{id} must not read as chat");
        }
        for id in [
            DEFAULT_MODEL,
            "onnx-community/Qwen2.5-Coder-0.5B-Instruct",
            "meta-llama/Llama-3.2-1B-Instruct",
            "mistralai/Mistral-7B-Instruct-v0.3",
            "google/gemma-3-1b-it",
            "microsoft/phi-4",
            "deepseek-ai/DeepSeek-R1-Distill-Qwen-1.5B",
            // Unknown/custom names are allowed through, never blocked.
            "my-custom-model",
            "acme/widget-9000",
            "",
        ] {
            assert!(!embedding_only_model(id), "{id} must not be embedding-only");
        }
        // Rerankers are cross-encoders, not embedding models.
        assert!(!embedding_only_model("BAAI/bge-reranker-base"));
        assert!(chat_only_model(DEFAULT_MODEL));
        assert!(!chat_only_model("acme/widget-9000"));
    }

    #[test]
    fn model_role_guard_fails_fast_with_the_fix() {
        let err = check_model_roles("Xenova/bge-small-en-v1.5", "").unwrap_err();
        assert!(err.contains("embedding-only"), "{err}");
        assert!(err.contains(DEFAULT_MODEL), "{err}");
        let err = check_model_roles("", DEFAULT_MODEL).unwrap_err();
        assert!(err.contains("chat/instruct"), "{err}");
        assert!(check_model_roles(DEFAULT_MODEL, "Xenova/bge-small-en-v1.5").is_ok());
        assert!(check_model_roles("", "").is_ok());
        assert!(check_model_roles("acme/widget-9000", "acme/encoder-1").is_ok());
    }

    #[test]
    fn only_loopback_http_endpoints_with_a_port_are_auto_started() {
        assert_eq!(
            loopback_host_port("http://127.0.0.1:8080/v1"),
            Some(("127.0.0.1".into(), 8080))
        );
        assert_eq!(
            loopback_host_port("http://localhost:9090/v1"),
            Some(("localhost".into(), 9090))
        );
        assert_eq!(
            loopback_host_port("http://[::1]:8080/v1"),
            Some(("::1".into(), 8080))
        );
        // Remote hosts, HTTPS and port-less endpoints are never spawned.
        assert_eq!(loopback_host_port("http://192.168.1.20:8080/v1"), None);
        assert_eq!(loopback_host_port("https://127.0.0.1:8080/v1"), None);
        assert_eq!(loopback_host_port("http://127.0.0.1/v1"), None);
        assert_eq!(loopback_host_port("not a url"), None);
    }

    #[test]
    fn placeholder_and_lane_models_use_the_default_onnx_model() {
        assert_eq!(model_for(""), DEFAULT_MODEL);
        assert_eq!(model_for(crate::provider::LOCAL_MODEL), DEFAULT_MODEL);
        assert_eq!(model_for("free:code"), DEFAULT_MODEL);
        assert_eq!(model_for("my-model"), "my-model");
        assert_eq!(model_for("/models/qwen"), "/models/qwen");
    }

    #[test]
    fn config_hash_is_fnv1a_and_stable() {
        // FNV-1a 64 of the empty string is the offset basis.
        assert_eq!(config_hash(""), "cbf29ce484222325");
        assert_eq!(config_hash("{}"), config_hash("{}"));
        assert_ne!(config_hash("{}"), config_hash("{ }"));
        let json = config_json(&crate::config::OnnxConfig::default());
        assert!(json.contains("\"precision\":\"auto\""));
        // The whole OnnxConfig serializes, memory hacks included, so the
        // server sees the admin gate and a settings change rehashes.
        assert!(
            json.contains("\"memory\":{\"admin_opt_in\":false"),
            "{json}"
        );
        assert!(json.contains("\"shared_memory_ipc\":true"), "{json}");
        assert!(json.contains("\"timer_resolution_ms\":1"), "{json}");
        let mut opted_in = crate::config::OnnxConfig::default();
        opted_in.memory.admin_opt_in = true;
        assert_ne!(config_hash(&json), config_hash(&config_json(&opted_in)));
    }

    #[test]
    fn memory_hacks_summary_renders_healthz_status() {
        let info = serde_json::json!({
            "status": "ok",
            "memory_hacks": {
                "admin_opt_in": false,
                "config": {"admin_opt_in": false},
                "mmap_weights": {"requested": true, "effective": true, "detail": "mmap"},
                "large_pages": {"requested": true, "effective": false,
                                "detail": "skipped: admin opt-in off"},
                "prefetch": {"requested": false, "effective": false, "detail": ""},
                "numa_aware": {"requested": true, "effective": false,
                               "detail": "not applicable: single NUMA node"}
            }
        });
        let line = memory_hacks_summary(&info).unwrap();
        assert!(line.starts_with("memory hacks: "), "{line}");
        assert!(line.contains("mmap_weights=on"), "{line}");
        assert!(line.contains("large_pages=skipped"), "{line}");
        assert!(line.contains("prefetch=off"), "{line}");
        assert!(line.contains("numa_aware=unavailable"), "{line}");
        assert!(!line.contains("config="), "{line}");
        // Older servers report nothing: no line, not an empty one.
        assert_eq!(
            memory_hacks_summary(&serde_json::json!({"status": "ok"})),
            None
        );
        assert_eq!(
            memory_hacks_summary(&serde_json::json!({"memory_hacks": {}})),
            None
        );
    }

    #[test]
    fn remote_provider_ids_use_the_default_onnx_model() {
        // Remote model ids mean nothing on this machine; they are meaningless
        // Hugging Face repo names, so they must not reach the first-run fetch.
        for remote in [
            "free:auto",
            "free:code",
            "free:smart",
            "free:tools",
            "vendor-auto/free",
            "gateway/free",
            "some-nested/model:free",
        ] {
            assert_eq!(model_for(remote), DEFAULT_MODEL, "{remote}");
        }
        // Local directory paths and real repo ids pass through untouched.
        assert_eq!(model_for("~/models/qwen"), "~/models/qwen");
        assert_eq!(model_for(DEFAULT_MODEL), DEFAULT_MODEL);
    }

    /// Minimal HTTP responder: answers every request with `response`
    /// (status line + headers + body chosen by the caller per path).
    fn mock_server(
        respond: impl Fn(&str) -> String + Send + 'static,
    ) -> (u16, std::thread::JoinHandle<()>) {
        use std::io::{Read as _, Write as _};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = Instant::now() + Duration::from_secs(30);
            while Instant::now() < deadline {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let mut buf = [0u8; 4096];
                        let read = stream.read(&mut buf).unwrap_or(0);
                        let request = String::from_utf8_lossy(&buf[..read]);
                        let path = request
                            .split_whitespace()
                            .nth(1)
                            .unwrap_or("/")
                            .to_string();
                        let _ = stream.write_all(respond(&path).as_bytes());
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        (port, handle)
    }

    fn http_response(status: &str, content_type: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    #[test]
    fn foreign_server_on_the_port_is_detected() {
        // Another chat UI squatting on the port: HTML at /, 501 elsewhere.
        let (port, _server) = mock_server(|path| {
            if path == "/" {
                http_response("200 OK", "text/html", "<h1>Hello there</h1>")
            } else {
                http_response(
                    "501 Unsupported method",
                    "text/html",
                    "Unsupported method",
                )
            }
        });
        let http = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent();
        let endpoint = format!("http://127.0.0.1:{port}/v1");
        assert_eq!(occupant(&http, &endpoint), Occupant::Foreign);
        // A free port is Free, and the shift search skips the foreign one.
        let shifted = shifted_port(&http, &endpoint).expect("a shifted port");
        assert!((port + 1..=port + 10).contains(&shifted), "{shifted}");
        assert_eq!(
            endpoint_with_port(&endpoint, shifted),
            Some(format!("http://127.0.0.1:{shifted}/v1"))
        );
    }

    #[test]
    fn our_server_and_openai_compatible_servers_are_not_foreign() {
        let http = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent();
        let (port, _ours) = mock_server(|path| {
            if path.ends_with("/healthz") {
                http_response(
                    "200 OK",
                    "application/json",
                    &format!(
                        "{{\"status\":\"ok\",\"version\":\"{SERVER_VERSION}\",\"model\":\"m\"}}"
                    ),
                )
            } else {
                http_response("404 Not Found", "text/plain", "nope")
            }
        });
        assert_eq!(
            occupant(&http, &format!("http://127.0.0.1:{port}/v1")),
            Occupant::Ours
        );
        // llama.cpp-style: no /healthz shape, but /v1/models is OpenAI's.
        let (port, _llama) = mock_server(|path| {
            if path.ends_with("/models") {
                http_response(
                    "200 OK",
                    "application/json",
                    "{\"data\":[{\"id\":\"llama\"}]}",
                )
            } else {
                http_response("404 Not Found", "text/plain", "nope")
            }
        });
        assert_eq!(
            occupant(&http, &format!("http://127.0.0.1:{port}/v1")),
            Occupant::OpenAiCompatible
        );
        assert!(is_our_health(&serde_json::json!({
            "status": "loading", "version": "2.1.1"
        })));
        assert!(!is_our_health(&serde_json::json!({"status": "ok"})));
        assert!(!is_our_health(&serde_json::json!({"hello": "there"})));
    }
}
