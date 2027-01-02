//! termed's built-in coding agent: no external agent installation required.
//!
//! It runs on local ONNX inference by default (no network, no API key) and
//! can also use a custom OpenAI-compatible endpoint. Its tool loop can list,
//! read, search, edit and create files,
//! and run commands (each command needs your approval).
//!
//! It is pure Rust, so it works anywhere termed runs — including Termux on
//! Android, where Node/Bun-based agents can't be installed. It speaks the same
//! Agent Client Protocol messages as an external agent, only over in-process
//! channels, so the agent panel treats it like any other ACP agent.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::aep::AepPatch;
use crate::agui::AGUIHub;
use crate::config::{AgentConfig, CommandPolicy};
use crate::core::ai_spine::{
    BlastRadius, ContextPack, MethodKind, VerificationPlan, compose_method_prompt,
    extract_proposed_edit, parse_method_output, toolchain_hint,
};
use crate::core::research::{
    AutonomyDecision, AutonomyLevel, ClaimKind, PatchProof, RepoContext, RouteOutcome, RoutingLog,
    RunEconomics, TrajectoryAction, TrajectoryMonitor, VerificationKind, classify_task,
    content_hash, mentioned_paths, parse_conflicts, parse_stack_frames, rank_locations,
    resolve_conflict_deterministic, revision_of, route_autonomy, search_tokens,
    test_strengthening_plan,
};
use crate::decisions::{
    DecisionContext, DecisionEngine, ModelSelector, PermissionPolicy, PermissionVerdict,
    default_engine, engine_for,
};
use crate::shell::{ShellAnalysis, analyze_command, build_shell_command_with};

mod provider;
use provider::*;
mod history;
use history::*;
mod text_edit;
use text_edit::*;
mod local;
use local::*;
mod read_loop;
use read_loop::*;
mod worker;
use worker::*;
mod turn;
use turn::*;
mod step;
use step::*;
mod tools;
use tools::*;
mod file_tools;
use file_tools::*;
mod ai_tools;
use ai_tools::*;
mod ai_methods;
use ai_methods::*;
mod edit_tools;
use edit_tools::*;
mod exec;
use exec::*;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod configured_tests;
#[cfg(test)]
mod stream_tests;
#[cfg(test)]
mod ai_tool_tests;

/// Output cap for on-device ONNX inference: small CPU models are slow, and a
/// runaway reply should not hold the turn open for the whole task budget.
const LOCAL_MAX_OUTPUT_TOKENS: usize = 2048;

/// Process-wide sequence for governed write orders. Sub-agents run
/// concurrently on separate workers, so the counter is global: the number
/// an order is granted is the order writes are issued in.
static WRITE_ORDER_SEQ: AtomicU64 = AtomicU64::new(0);

/// Start the agent thread. `out` receives the JSON-RPC messages an external
/// agent would print; the returned sender takes the messages we'd write to it.
pub fn spawn(cwd: PathBuf, out: impl Fn(Value) + Send + Sync + 'static) -> Sender<Value> {
    spawn_configured(cwd, AgentConfig::default(), String::new(), out)
}

pub fn spawn_configured(
    cwd: PathBuf,
    options: AgentConfig,
    skill_context: String,
    out: impl Fn(Value) + Send + Sync + 'static,
) -> Sender<Value> {
    spawn_configured_with_agui(
        cwd,
        options,
        skill_context,
        AGUIHub::new(),
        Arc::new(AtomicBool::new(false)),
        out,
    )
}

pub fn spawn_configured_with_agui(
    cwd: PathBuf,
    options: AgentConfig,
    skill_context: String,
    agui: AGUIHub,
    always_allow: Arc<AtomicBool>,
    out: impl Fn(Value) + Send + Sync + 'static,
) -> Sender<Value> {
    let (to_agent, inbox) = channel::<Value>();
    let (work_tx, work_rx) = channel::<Value>();
    let (reply_tx, reply_rx) = channel::<Value>();
    let cancel = Arc::new(AtomicBool::new(false));
    // Dispatcher: cancellations and permission answers must get through
    // while the worker is busy streaming a reply.
    let c2 = cancel.clone();
    std::thread::spawn(move || {
        for msg in inbox {
            let method = msg.get("method").and_then(Value::as_str);
            match method {
                Some("session/cancel") => c2.store(true, Ordering::SeqCst),
                None => {
                    let _ = reply_tx.send(msg);
                }
                Some(_) => {
                    if method == Some("session/prompt") {
                        c2.store(false, Ordering::SeqCst);
                    }
                    if work_tx.send(msg).is_err() {
                        break;
                    }
                }
            }
        }
        c2.store(true, Ordering::SeqCst);
    });
    let out: Arc<dyn Fn(Value) + Send + Sync> = Arc::new(out);
    std::thread::spawn(move || {
        let mut options = options;
        // A primary "auto" that reached the built-in worker means local
        // inference (sub-agents inherit a concrete provider before spawn).
        if options.provider == "auto" {
            options.provider = "local".into();
        }
        let mut w = Worker::new(cwd, out, reply_rx, cancel);
        w.agui = agui;
        w.adopt_always_allow(always_allow);
        if !options.model.is_empty() {
            w.model = options.model.clone();
        } else if options.uses_local() {
            w.model = crate::provider::LOCAL_MODEL.into();
        } else {
            // Custom endpoint: discovered from /models on first use.
            w.model = String::new();
        }
        // Persisted decision configuration: Jev endpoint and risk
        // thresholds. TERMED_AUTO_ALLOW=0 still forces ask-always.
        let decisions = engine_for(&options.jev_url);
        w.policy.set_engine(decisions.clone());
        w.decisions = decisions.clone();
        w.model_selector = ModelSelector::new(decisions);
        let auto_allow = if std::env::var("TERMED_AUTO_ALLOW")
            .map(|v| v == "0")
            .unwrap_or(false)
        {
            0.0
        } else {
            options.auto_allow_threshold
        };
        w.policy.set_thresholds(auto_allow, options.block_threshold);
        w.options = options;
        w.runtime = crate::ai::Runtime::new(w.options.read_only);
        w.skill_context = skill_context;
        for msg in work_rx {
            w.handle(msg);
        }
    });
    to_agent
}

/// Per-turn research wiring state: the autonomy route chosen for this
/// task, the verifier-carrying proof bundle assembled from everything
/// the turn actually did, and the trajectory monitor watching the tool
/// loop. Session-level context/log/economics live on the Worker.
struct TurnResearch {
    decision: AutonomyDecision,
    record_index: usize,
    proof: PatchProof,
    monitor: TrajectoryMonitor,
    /// Effective step cap after routing (deterministic/agentless turns
    /// are pipelines, not open-ended exploration).
    step_cap: usize,
    tokens: u64,
    /// Max provider usage reported within the current step, so repeated
    /// usage events in one stream are not double-counted.
    step_usage_max: u64,
    /// Interventions already fired this turn (re-armed on milestone).
    fired: HashSet<&'static str>,
    /// Independent verification demanded (multi-trajectory route or
    /// trajectory oscillation) before the result may be accepted.
    verifier_required: bool,
    /// Hints queued for injection after the current tool batch, so
    /// history ordering (assistant -> tool results -> user) stays valid.
    pending_hints: Vec<String>,
    stop_reason: Option<String>,
    escalated: bool,
}

struct Worker {
    cwd: PathBuf,
    options: AgentConfig,
    skill_context: String,
    out: Arc<dyn Fn(Value) + Send + Sync>,
    replies: Receiver<Value>,
    cancel: Arc<AtomicBool>,
    http: ureq::Agent,
    model: String,
    models: Vec<(String, String)>,
    history: Vec<Value>,
    dynamic_tools: Vec<Value>,
    /// Lazily built tool schema for the effective options + dynamic tools,
    /// keyed by their serialized fingerprint. Any effective-state change
    /// (including a read_only or profile flip) changes the key.
    tools_schema_cache: Option<(String, Arc<Vec<Value>>)>,
    /// Lazily built non-local system prompt, keyed by every input that
    /// determines its content. The local-model prompt is never cached:
    /// it embeds live workspace listings and history-dependent snippets.
    system_prompt_cache: Option<(String, String)>,
    next_id: u64,
    next_tool_id: u64,
    used_tool_ids: HashSet<String>,
    /// Partial write_file salvages performed in the current turn (see
    /// ModelResponse::salvage_write); reset when a turn starts and capped
    /// so a model that keeps overrunning cannot loop forever.
    salvage_count: u32,
    /// Identical read-only tool calls (name + arguments) already executed
    /// this turn, with their result. A flaky provider/router that keeps
    /// interrupting streams can make the model re-issue the same
    /// read_file/list_files forever; repeats are answered from here with
    /// an explicit note instead of re-executing, and a hard repeat cap
    /// ends the turn (see the tool loop in `step`). Cleared on any
    /// non-read tool call (the workspace may have changed) and per turn.
    recent_reads: HashMap<String, (u32, String)>,
    /// Consecutive overlapping same-file re-read streak (see ReadLoopGuard).
    read_loop: ReadLoopGuard,
    /// Shared "Always allow" grant for command execution. The handle is
    /// shared across the delegation tree (see adopt_always_allow): a grant
    /// given to one worker is honored by workers spawned afterwards,
    /// instead of every sub-agent re-asking for the same tool kind.
    always_allow_commands: Arc<AtomicBool>,
    policy: PermissionPolicy,
    model_selector: ModelSelector,
    decisions: Arc<dyn DecisionEngine>,
    agui: AGUIHub,
    /// Local ONNX server in use. Set when local inference is selected, when
    /// a custom provider failed over to it, or via the local_inference tool.
    /// While set, requests go to the machine, not the network.
    local: Option<crate::config::LocalInference>,
    /// The model requested for the current local load, before failover or
    /// server-side defaulting can replace it.
    local_requested_model: String,
    /// Custom-provider model and model list to return to if local
    /// inference (entered by failover) fails.
    saved_custom: Option<(String, Vec<(String, String)>)>,
    /// True when on-device inference was requested by the user (via the
    /// local_inference tool) rather than by failover: keep it across turns
    /// instead of reverting to the custom provider.
    local_sticky: bool,
    /// Cached retrieval index for auto-context, keyed by workspace
    /// fingerprint so unchanged workspaces are not re-chunked per turn.
    retrieval_cache: Option<(u64, std::sync::Arc<crate::embeddings::Index>)>,
    /// Host replies that arrived while a different request was being awaited.
    stashed: HashMap<u64, Value>,
    /// Absolute end of the current turn's task budget, set when the turn
    /// starts. Per-call HTTP/host/permission waits cap at the remaining
    /// budget instead of each getting a fresh task_timeout (which let a
    /// turn overshoot its deadline by a whole extra timeout per call).
    /// The inherited root deadline itself is not plumbed into the worker;
    /// this is turn-start + task_timeout, the closest knowable bound.
    turn_deadline: Option<Instant>,
    /// Modern agentic runtime controls: scoped capabilities, replay
    /// protection, audit telemetry, and failure containment.
    runtime: crate::ai::Runtime,
    /// Connected MCP servers autodiscovered on this machine, lazily
    /// connected on first tool-schema build. Their tools join the agent
    /// surface namespaced `server__tool`, permission-gated per call.
    mcp: Option<crate::mcp::McpHub>,
    /// Round 40: real MCP host (roots = workspace, gated sampling/
    /// elicitation) instead of NullHost. Sampling provider/approver
    /// install via `install_mcp_sampling`; until then sampling is
    /// refused honestly and roots are advertised for real.
    mcp_host: crate::mcp::ProviderHost,
    /// Compiled, provenance-bearing context claims accumulated from
    /// exploration across turns (RP-02). Injected compactly each turn;
    /// invalidated when a claimed file changes under the agent.
    repo_context: RepoContext,
    /// Autonomy routing decisions + outcomes for regret analysis.
    routing_log: RoutingLog,
    /// Session run economics: attempts, accepted, tokens, review.
    economics: RunEconomics,
    /// Research state for the turn in flight, if any.
    turn_research: Option<TurnResearch>,
}

enum Step {
    Cancelled,
    Failed(String, Option<u16>),
}
