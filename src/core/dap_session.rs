//! Live Debug Adapter Protocol (DAP) client session (shared core).
//!
//! [`super::debug`] owns the surface-agnostic data model (breakpoints,
//! launch configurations) and the wire framing / request builders. This
//! module is the session driver on top of it: it spawns a real debug
//! adapter process, speaks DAP over the adapter's stdin/stdout, and turns
//! the asynchronous protocol into a small poll-based API that both the TUI
//! and the desktop UI can drive from their event loops without blocking:
//!
//! ```text
//! let mut session = DapSession::launch(&argv, &config, &breakpoints, cwd)?;
//! loop {
//!     for event in session.poll() { /* render event / state */ }
//!     if matches!(session.state(), SessionState::Stopped { .. }) {
//!         session.request_stack()?;          // threads -> stackTrace
//!         // after the next poll: session.stack()
//!     }
//! }
//! ```
//!
//! Design notes:
//!
//! * **Non-blocking launch.** [`DapSession::launch`] spawns the adapter and
//!   pipelines `initialize`, `launch`, one `setBreakpoints` per file in the
//!   breakpoint store, and `configurationDone`, then returns immediately
//!   with state [`SessionState::Initializing`]. Progress arrives through
//!   [`DapSession::poll`]. Pipelining (rather than waiting for the
//!   `initialized` event before sending breakpoints) keeps launch a single
//!   synchronous step for both surfaces; adapters read requests in order
//!   off the stream.
//! * **Reader thread.** A background thread owns the adapter's stdout,
//!   splits the byte stream into DAP frames with [`FrameReader`], and
//!   forwards complete JSON messages over an `mpsc` channel. A second
//!   thread forwards adapter stderr lines as output (stderr is never a DAP
//!   channel; leaving it unread could deadlock a chatty adapter, and
//!   inheriting it would corrupt the TUI). Neither thread panics on EOF or
//!   I/O errors; EOF is reported to `poll` as termination.
//! * **Request correlation.** Every request gets a monotonically increasing
//!   `seq`; pending requests are tracked by `seq -> command` so responses
//!   can be dispatched (and auto-chained: `threads` -> `stackTrace`,
//!   `scopes` -> `variables`) even when several are in flight.
//! * **Reverse requests.** Adapters may send requests back to the client.
//!   `runInTerminal` is honoured by spawning the requested process (the
//!   initialize request in [`super::debug`] advertises support for it);
//!   anything else is answered with a failure response rather than left
//!   hanging, which would stall the adapter.
//! * **Line numbers** in [`StackFrame`] are 0-based (editor convention,
//!   matching [`super::debug`]); DAP's 1-based lines/columns are converted
//!   exactly once, when a `stackTrace` response is parsed.
//! * **Teardown.** [`DapSession::disconnect`] sends `disconnect`, closes
//!   stdin, and kills the adapter (and any `runInTerminal` debuggee).
//!   Dropping a session kills the adapter too, so a forgotten session can
//!   never leak a process.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use super::debug::{
    BreakpointStore, LaunchConfig, dap_frame, initialize_request, set_breakpoints_request,
};

/// Maximum number of output lines retained in [`DapSession::output_log`].
pub const MAX_OUTPUT_LINES: usize = 500;

/// Largest single DAP frame [`FrameReader`] will buffer (64 MiB). A header
/// claiming more than this is treated as corruption and resynchronised past,
/// so a misbehaving adapter cannot grow the buffer without bound.
const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;

/// Header bytes buffered without a `\r\n\r\n` separator before the reader
/// assumes garbage and resynchronises.
const MAX_HEADER_BYTES: usize = 16 * 1024;

// ---------------------------------------------------------------------------
// Public data model
// ---------------------------------------------------------------------------

/// Lifecycle state of a debug session, as rendered by both surfaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionState {
    /// No session has been launched (only reachable before `launch`, or in
    /// tests); a launched session starts at `Initializing`.
    Idle,
    /// Adapter spawned; initialize/launch/breakpoints/configurationDone are
    /// in flight and the debuggee has not reported running or stopped yet.
    Initializing,
    /// Debuggee is executing.
    Running,
    /// Debuggee is stopped (breakpoint, step, pause, exception, entry...).
    /// `thread_id` is the thread execution controls act on; `reason` is the
    /// adapter's reason string (`"breakpoint"`, `"step"`, `"exception"`, ...).
    Stopped { thread_id: i64, reason: String },
    /// Session ended: debuggee exited, adapter terminated, or disconnect.
    Terminated,
    /// Session failed irrecoverably (adapter rejected initialize/launch,
    /// broken pipe, ...). The string is human-readable.
    Failed(String),
}

/// One frame of a stopped thread's call stack. `line`/`column` are 0-based.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackFrame {
    pub id: i64,
    pub name: String,
    /// Source file path, when the adapter provides one (frames in generated
    /// or native code may not have a path).
    pub path: Option<String>,
    /// 0-based line.
    pub line: usize,
    /// 0-based column.
    pub column: usize,
}

/// One variable in a scope (or a child of an expandable variable).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub value: String,
    /// Adapter-reported type name; empty when the adapter omits it.
    pub ty: String,
    /// Non-zero when this variable has children that can be fetched with a
    /// `variables` request using this reference.
    pub variables_reference: i64,
}

/// A user-visible thing that happened in the session, returned by
/// [`DapSession::poll`]. `kind` is a stable machine-readable tag
/// (`"output"`, `"stopped"`, `"continued"`, `"terminated"`, `"exited"`,
/// `"initialized"`, `"response"`, `"error"`, `"threads"`, `"stack"`,
/// `"variables"`, `"evaluate"`, `"thread"`, `"breakpoint"`, `"process"`,
/// `"request"`); `summary` is a one-line human-readable description.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DapEvent {
    pub kind: String,
    pub summary: String,
}

impl DapEvent {
    fn new(kind: &str, summary: impl Into<String>) -> DapEvent {
        DapEvent {
            kind: kind.to_string(),
            summary: summary.into(),
        }
    }
}

// ---------------------------------------------------------------------------
// Pure protocol helpers
// ---------------------------------------------------------------------------

/// A parsed DAP message. For responses, `seq` is the `request_seq` of the
/// request being answered (falling back to the message's own `seq` when the
/// adapter omits `request_seq`), because that is what correlates a response
/// with the pending request that produced it.
#[derive(Clone, Debug, PartialEq)]
pub enum DapMessage {
    Response {
        seq: i64,
        command: String,
        success: bool,
        body: serde_json::Value,
        message: Option<String>,
    },
    Event {
        event: String,
        body: serde_json::Value,
    },
    /// A reverse request from the adapter to the client.
    Request { command: String },
}

/// Parse one DAP JSON message. Returns `None` for invalid JSON, non-object
/// JSON, or an unrecognised/missing `type`.
pub fn parse_message(json: &str) -> Option<DapMessage> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let obj = value.as_object()?;
    match obj.get("type").and_then(|v| v.as_str())? {
        "response" => Some(DapMessage::Response {
            seq: obj
                .get("request_seq")
                .and_then(|v| v.as_i64())
                .or_else(|| obj.get("seq").and_then(|v| v.as_i64()))
                .unwrap_or(0),
            command: obj
                .get("command")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            success: obj
                .get("success")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            body: obj.get("body").cloned().unwrap_or(serde_json::Value::Null),
            message: obj
                .get("message")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
        }),
        "event" => Some(DapMessage::Event {
            event: obj.get("event").and_then(|v| v.as_str())?.to_string(),
            body: obj.get("body").cloned().unwrap_or(serde_json::Value::Null),
        }),
        "request" => Some(DapMessage::Request {
            command: obj.get("command").and_then(|v| v.as_str())?.to_string(),
        }),
        _ => None,
    }
}

/// Streaming splitter for DAP's `Content-Length` framing.
///
/// Feed arbitrary byte chunks (partial frames, several coalesced frames,
/// frames split mid-header or mid-UTF-8-sequence) to [`FrameReader::push`]
/// and get back every complete JSON message, in order. Corrupt headers are
/// skipped past so one bad frame cannot wedge the stream forever.
#[derive(Clone, Debug, Default)]
pub struct FrameReader {
    buffer: Vec<u8>,
}

impl FrameReader {
    pub fn new() -> FrameReader {
        FrameReader { buffer: Vec::new() }
    }

    /// Discard any buffered partial frame.
    pub fn clear(&mut self) {
        self.buffer.clear();
    }

    /// Push a chunk of adapter output; returns the JSON body of every frame
    /// completed by this chunk.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        self.buffer.extend_from_slice(bytes);
        let mut messages = Vec::new();
        loop {
            if self.buffer.is_empty() {
                break;
            }
            if let Some((json, consumed)) = super::debug::parse_dap_frame(&self.buffer) {
                messages.push(json);
                self.buffer.drain(..consumed);
                continue;
            }
            // No complete frame. Decide whether we are merely waiting for
            // more bytes or staring at corruption we should resync past.
            match header_separator(&self.buffer) {
                None => {
                    // Header not finished yet. If it grows absurdly large
                    // without a separator it is not a header at all; keep
                    // only a tail that could still complete a separator.
                    if self.buffer.len() > MAX_HEADER_BYTES {
                        let keep = 3.min(self.buffer.len());
                        self.buffer.drain(..self.buffer.len() - keep);
                    }
                    break;
                }
                Some(sep) => match header_content_length(&self.buffer[..sep]) {
                    // Valid header, body still in flight: wait for more.
                    Some(len) if len <= MAX_FRAME_BYTES => break,
                    // Missing/invalid/oversized Content-Length: drop this
                    // header block and try to resynchronise on what follows.
                    _ => {
                        self.buffer.drain(..sep + 4);
                    }
                },
            }
        }
        messages
    }
}

/// Byte offset of the `\r\n\r\n` header/body separator, if present.
fn header_separator(bytes: &[u8]) -> Option<usize> {
    bytes.windows(4).position(|w| w == b"\r\n\r\n")
}

/// The `Content-Length` value from a header block, or `None` if the block is
/// malformed (a line without a colon, no Content-Length, or a non-numeric
/// value). Other headers are tolerated and ignored.
fn header_content_length(header: &[u8]) -> Option<usize> {
    let text = std::str::from_utf8(header).ok()?;
    let mut length = None;
    for line in text.split("\r\n") {
        let (name, value) = line.split_once(':')?;
        if name.trim().eq_ignore_ascii_case("content-length") {
            length = Some(value.trim().parse::<usize>().ok()?);
        }
    }
    length
}

/// Build a DAP request JSON string. `arguments` may be
/// [`serde_json::Value::Null`] for argument-less commands.
pub fn request_json(seq: u64, command: &str, arguments: serde_json::Value) -> String {
    let mut obj = serde_json::json!({
        "seq": seq,
        "type": "request",
        "command": command,
    });
    if !arguments.is_null() {
        obj["arguments"] = arguments;
    }
    obj.to_string()
}

/// The `launch` request arguments for a configuration. `cwd` is the fallback
/// working directory when the configuration does not specify its own.
pub fn launch_arguments(config: &LaunchConfig, cwd: &Path) -> serde_json::Value {
    let env: serde_json::Map<String, serde_json::Value> = config
        .env
        .iter()
        .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
        .collect();
    serde_json::json!({
        "name": config.name,
        "request": "launch",
        "program": config.program,
        "args": config.args,
        "cwd": config.cwd.clone().unwrap_or_else(|| cwd.display().to_string()),
        "env": env,
        "stopOnEntry": config.stop_on_entry,
        "noDebug": false,
        "console": "integratedTerminal",
    })
}

/// Parse the `stackFrames` array of a `stackTrace` response body into
/// 0-based editor frames. Malformed entries are skipped, never fatal.
pub fn parse_stack_frames(body: &serde_json::Value) -> Vec<StackFrame> {
    let Some(frames) = body.get("stackFrames").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    frames
        .iter()
        .filter_map(|frame| {
            let id = frame.get("id").and_then(|v| v.as_i64())?;
            let name = frame
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("<unknown>")
                .to_string();
            let path = frame
                .get("source")
                .and_then(|s| s.get("path"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            // DAP lines/columns are 1-based; the editor is 0-based.
            let line = frame
                .get("line")
                .and_then(|v| v.as_u64())
                .map(|n| (n as usize).saturating_sub(1))
                .unwrap_or(0);
            let column = frame
                .get("column")
                .and_then(|v| v.as_u64())
                .map(|n| (n as usize).saturating_sub(1))
                .unwrap_or(0);
            Some(StackFrame {
                id,
                name,
                path,
                line,
                column,
            })
        })
        .collect()
}

/// Parse the `variables` array of a `variables` response body.
pub fn parse_variables(body: &serde_json::Value) -> Vec<Variable> {
    let Some(vars) = body.get("variables").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    vars.iter()
        .filter_map(|var| {
            Some(Variable {
                name: var.get("name").and_then(|v| v.as_str())?.to_string(),
                value: var
                    .get("value")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string(),
                ty: var
                    .get("type")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string(),
                variables_reference: var
                    .get("variablesReference")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0),
            })
        })
        .collect()
}

/// Candidate adapter argv for debugging `program`, chosen by file extension.
///
/// This only *names* a candidate; whether the adapter binary exists (and is
/// the right version) is checked when [`DapSession::launch`] spawns it.
/// Returns `None` when term-ed has no known stdio DAP adapter for the type:
///
/// * JavaScript/TypeScript need Microsoft's `js-debug` adapter, which is
///   a TCP DAP server (`node dapDebugServer.js <port>`), not a stdio
///   binary, and `node --inspect` speaks CDP, not DAP — so `.js`/`.ts`
///   return `None` here; use [`discover_js_debug_adapter`] +
///   [`DapSession::launch_js_debug`] for the TCP path.
/// * Java needs the `java-debug` plugin inside a language server, and PHP
///   needs the `php-debug` adapter script; neither has a stable PATH name.
pub fn adapter_for_program(program: &str) -> Option<Vec<String>> {
    let ext = Path::new(program)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let argv: &[&str] = match ext.as_str() {
        // debugpy's adapter entry point speaks DAP over stdio.
        "py" | "pyw" => &["python3", "-m", "debugpy.adapter"],
        // Native code via LLVM's DAP adapter.
        "rs" | "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "swift" | "zig" | "d" => &["lldb-dap"],
        // Delve's DAP server (stdio by default).
        "go" => &["dlv", "dap"],
        // Samsung's .NET debugger in VS Code (DAP) interpreter mode.
        "cs" | "fs" | "vb" => &["netcoredbg", "--interpreter=vscode"],
        // Ruby's debug gem. NOTE: `rdbg --open` normally listens on a TCP
        // port for a DAP client to connect to; this candidate is the
        // documented starting point and may need a socket-mode session
        // driver on systems where stdio mode is unavailable.
        "rb" => &["rdbg", "--open", "--port", "0"],
        _ => return None,
    };
    Some(argv.iter().map(|s| s.to_string()).collect())
}

/// Truncate a summary to a single display line, char-boundary safe.
fn one_line(text: &str, max_chars: usize) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    let trimmed = flat.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let cut: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

// ---------------------------------------------------------------------------
// Session
// ---------------------------------------------------------------------------

/// Messages from the reader threads to [`DapSession::poll`].
enum ReaderMsg {
    /// One complete DAP JSON message from adapter stdout.
    Frame(String),
    /// One line of adapter stderr (diagnostics, not protocol).
    Stderr(String),
    /// Adapter stdout reached EOF or errored; no more frames will arrive.
    Eof,
}

/// A live debug session: one adapter process plus the protocol state both
/// surfaces render. Drive it with [`DapSession::poll`] from the event loop;
/// execution controls and queries are fire-and-forget requests whose results
/// land in the session (and surface as [`DapEvent`]s) on a later poll.
pub struct DapSession {
    child: Option<Child>,
    /// Adapter input: child stdin (stdio adapters) or the TCP
    /// stream (js-debug server). Named for the stdio origin.
    stdin: Option<Box<dyn Write + Send>>,
    /// Processes spawned for `runInTerminal` reverse requests, killed with
    /// the session so debuggees never outlive their debugger.
    debuggees: Vec<Child>,
    inbox: Receiver<ReaderMsg>,
    /// Cleared by the stdout reader thread on EOF; lets `is_alive` (which
    /// takes `&self`) notice adapter death between polls.
    reader_alive: Arc<AtomicBool>,
    reader_closed: bool,
    state: SessionState,
    next_seq: u64,
    /// In-flight requests: seq -> command name.
    pending: HashMap<u64, String>,
    config_name: String,
    /// Capabilities object from the `initialize` response, once received.
    capabilities: Option<serde_json::Value>,
    /// Thread execution controls act on (from the last `stopped` event or
    /// `threads` response); defaults to 1, the near-universal main thread.
    current_thread_id: i64,
    threads: Vec<(i64, String)>,
    stack: Vec<StackFrame>,
    variables: Vec<Variable>,
    last_evaluation: Option<String>,
    output_log: Vec<String>,
    /// Partial output line not yet terminated by a newline; debuggee output
    /// arrives in arbitrary chunks, so lines are reassembled here.
    partial_output: String,
}

impl DapSession {
    /// Spawn `adapter_argv` and start debugging `config` with the
    /// breakpoints in `breakpoints`, working from `cwd`.
    ///
    /// Non-blocking: `initialize`, `launch`, `setBreakpoints` (one request
    /// per file present in the store), and `configurationDone` are all sent
    /// before returning; the session starts in
    /// [`SessionState::Initializing`] and progresses via `poll`.
    ///
    /// Errors only cover failures to *start*: empty adapter argv, empty
    /// program, adapter binary missing/not executable, or a broken pipe
    /// while sending the opening requests. Adapter-side rejections of
    /// initialize/launch arrive asynchronously as
    /// [`SessionState::Failed`] via `poll`.
    pub fn launch(
        adapter_argv: &[String],
        config: &LaunchConfig,
        breakpoints: &BreakpointStore,
        cwd: &Path,
    ) -> Result<DapSession, String> {
        if adapter_argv.is_empty() || adapter_argv[0].trim().is_empty() {
            return Err("no debug adapter command given".to_string());
        }
        if config.program.trim().is_empty() {
            return Err(format!(
                "launch configuration '{}' has no program",
                config.name
            ));
        }

        let mut child = Command::new(&adapter_argv[0])
            .args(&adapter_argv[1..])
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                format!(
                    "cannot start debug adapter '{}': {e}",
                    adapter_argv.join(" ")
                )
            })?;

        let stdin: Option<Box<dyn Write + Send>> = child
            .stdin
            .take()
            .map(|s| Box::new(s) as Box<dyn Write + Send>);
        let stdout: Option<Box<dyn Read + Send>> = child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>);
        let stderr = child.stderr.take();
        let launch_args = launch_arguments(config, cwd);
        Self::from_transport(
            child, stdin, stdout, stderr, config, breakpoints, cwd, launch_args,
        )
    }

    /// UE-281 (round 40): launch JavaScript/TypeScript through
    /// Microsoft's js-debug adapter. js-debug is a TCP DAP server
    /// (`node dapDebugServer.js <port> <host>`), not a stdio adapter,
    /// so this discovers it (see [`discover_js_debug_adapter`]),
    /// spawns the server on a free loopback port, connects, and runs
    /// the same initialize/launch/setBreakpoints/configurationDone
    /// pipeline as stdio adapters. Honest failure when no adapter or
    /// no `node` is found — callers fall back to the terminal.
    pub fn launch_js_debug(
        config: &LaunchConfig,
        breakpoints: &BreakpointStore,
        cwd: &Path,
    ) -> Result<DapSession, String> {
        if config.program.trim().is_empty() {
            return Err(format!(
                "launch configuration '{}' has no program",
                config.name
            ));
        }
        let adapter = discover_js_debug_adapter().ok_or_else(|| {
            "no js-debug adapter found (looked in $TERM_ED_JS_DEBUG_SERVER,              PATH, VS Code/Cursor extensions, Mason, and system locations);              install vscode-js-debug or set TERM_ED_JS_DEBUG_SERVER to              dapDebugServer.js"
                .to_string()
        })?;
        // Reserve a free loopback port, then hand it to the server.
        let port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .and_then(|l| l.local_addr())
            .map(|a| a.port())
            .map_err(|e| format!("cannot reserve a port for js-debug: {e}"))?;
        let argv = adapter.server_argv(port);
        let mut child = Command::new(&argv[0])
            .args(&argv[1..])
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start js-debug '{}': {e}", argv.join(" ")))?;
        let stderr = child.stderr.take();
        // The server prints "Debug server listening at ..." on stdout;
        // drain it so it can never block, forwarding lines as output.
        let server_stdout = child.stdout.take();

        // Connect with a bounded retry while the server starts.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let stream = loop {
            match std::net::TcpStream::connect(("127.0.0.1", port)) {
                Ok(stream) => break stream,
                Err(e) => {
                    if let Ok(Some(status)) = child.try_wait() {
                        return Err(format!(
                            "js-debug server exited ({status}) before accepting                              a connection on port {port}"
                        ));
                    }
                    if std::time::Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(format!(
                            "js-debug server did not accept a connection on                              127.0.0.1:{port} within 10s: {e}"
                        ));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        };
        let _ = stream.set_nodelay(true);
        let reader_stream = stream
            .try_clone()
            .map_err(|e| format!("cannot clone js-debug connection: {e}"))?;
        let writer: Option<Box<dyn Write + Send>> =
            Some(Box::new(stream) as Box<dyn Write + Send>);
        let reader: Option<Box<dyn Read + Send>> =
            Some(Box::new(reader_stream) as Box<dyn Read + Send>);
        // Drain server stdout in the background (listening banner).
        if let Some(mut out) = server_stdout {
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = out.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                }
            });
        }
        let launch_args = js_launch_arguments(config, cwd);
        Self::from_transport(
            child, writer, reader, stderr, config, breakpoints, cwd, launch_args,
        )
    }

    /// Shared session construction for stdio and TCP adapters:
    /// reader/stderr threads plus the pipelined opening handshake.
    #[allow(clippy::too_many_arguments)]
    fn from_transport(
        child: Child,
        stdin: Option<Box<dyn Write + Send>>,
        stdout: Option<Box<dyn Read + Send>>,
        stderr: Option<std::process::ChildStderr>,
        config: &LaunchConfig,
        breakpoints: &BreakpointStore,
        _cwd: &Path,
        launch_args: serde_json::Value,
    ) -> Result<DapSession, String> {
        let (tx, rx) = mpsc::channel::<ReaderMsg>();
        let reader_alive = Arc::new(AtomicBool::new(true));

        // Adapter reader: frame splitting + forwarding. Never panics;
        // EOF and read errors both end the thread after an Eof notice.
        if let Some(mut stdout) = stdout {
            let tx = tx.clone();
            let alive = Arc::clone(&reader_alive);
            std::thread::spawn(move || {
                let mut reader = FrameReader::new();
                let mut chunk = [0u8; 8192];
                loop {
                    match stdout.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => {
                            for frame in reader.push(&chunk[..n]) {
                                if tx.send(ReaderMsg::Frame(frame)).is_err() {
                                    alive.store(false, Ordering::SeqCst);
                                    return;
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
                alive.store(false, Ordering::SeqCst);
                let _ = tx.send(ReaderMsg::Eof);
            });
        } else {
            reader_alive.store(false, Ordering::SeqCst);
        }

        // Stderr forwarder: adapter diagnostics become output lines.
        if let Some(stderr) = stderr {
            let tx = tx.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines() {
                    match line {
                        Ok(line) => {
                            if tx.send(ReaderMsg::Stderr(line)).is_err() {
                                return;
                            }
                        }
                        Err(_) => return,
                    }
                }
            });
        }
        drop(tx);

        let mut session = DapSession {
            child: Some(child),
            stdin,
            debuggees: Vec::new(),
            inbox: rx,
            reader_alive,
            reader_closed: false,
            state: SessionState::Initializing,
            next_seq: 1,
            pending: HashMap::new(),
            config_name: config.name.clone(),
            capabilities: None,
            current_thread_id: 1,
            threads: Vec::new(),
            stack: Vec::new(),
            variables: Vec::new(),
            last_evaluation: None,
            output_log: Vec::new(),
            partial_output: String::new(),
        };

        let opening = (|| -> Result<(), String> {
            let seq = session.alloc_seq();
            session.write_json(&initialize_request(seq), seq, "initialize")?;
            session.send_request("launch", launch_args)?;

            let mut files: Vec<&str> = Vec::new();
            for bp in &breakpoints.breakpoints {
                if !files.contains(&bp.path.as_str()) {
                    files.push(bp.path.as_str());
                }
            }
            for path in files {
                let bps = breakpoints.for_file(path);
                let seq = session.alloc_seq();
                let json = set_breakpoints_request(seq, path, &bps);
                session.write_json(&json, seq, "setBreakpoints")?;
            }

            session.send_request("configurationDone", serde_json::json!({}))?;
            Ok(())
        })();

        match opening {
            Ok(()) => Ok(session),
            Err(e) => {
                session.disconnect();
                Err(e)
            }
        }
    }


    // -- state accessors ----------------------------------------------------

    pub fn state(&self) -> &SessionState {
        &self.state
    }

    /// Whether the adapter process is believed to still be running. Turns
    /// false on disconnect, termination/failure, or adapter stdout EOF
    /// (noticed by the reader thread even between polls).
    pub fn is_alive(&self) -> bool {
        self.child.is_some()
            && self.reader_alive.load(Ordering::SeqCst)
            && !matches!(
                self.state,
                SessionState::Terminated | SessionState::Failed(_)
            )
    }

    /// Adapter capabilities from the `initialize` response, once received.
    pub fn capabilities(&self) -> Option<&serde_json::Value> {
        self.capabilities.as_ref()
    }

    /// Threads from the most recent `threads` response: `(id, name)`.
    pub fn threads(&self) -> &[(i64, String)] {
        &self.threads
    }

    /// Call stack from the most recent `stackTrace` response (empty until
    /// [`DapSession::request_stack`] completes, and cleared on each stop so
    /// a stale stack is never shown for a new stop).
    pub fn stack(&self) -> &[StackFrame] {
        &self.stack
    }

    /// Variables from the most recent `variables` response.
    pub fn variables(&self) -> &[Variable] {
        &self.variables
    }

    /// Result of the most recent successful `evaluate`, if any.
    pub fn last_evaluation(&self) -> Option<&str> {
        self.last_evaluation.as_deref()
    }

    /// Debuggee/adapter output, oldest first, capped at
    /// [`MAX_OUTPUT_LINES`] lines.
    pub fn output_log(&self) -> &[String] {
        &self.output_log
    }

    // -- execution controls -------------------------------------------------

    /// Resume execution of the stopped thread.
    pub fn continue_exec(&mut self) -> Result<(), String> {
        let thread_id = self.current_thread_id;
        self.send_request(
            "continue",
            serde_json::json!({ "threadId": thread_id, "singleThread": false }),
        )?;
        self.mark_running();
        Ok(())
    }

    /// Step over the current line/statement.
    pub fn next(&mut self) -> Result<(), String> {
        self.step_request("next")
    }

    /// Step into the call on the current line, if any.
    pub fn step_in(&mut self) -> Result<(), String> {
        self.step_request("stepIn")
    }

    /// Step out of the current function.
    pub fn step_out(&mut self) -> Result<(), String> {
        self.step_request("stepOut")
    }

    fn step_request(&mut self, command: &str) -> Result<(), String> {
        let thread_id = self.current_thread_id;
        self.send_request(command, serde_json::json!({ "threadId": thread_id }))?;
        // The debuggee runs until the next stopped event; reflect that
        // immediately so controls disable/enable correctly.
        self.mark_running();
        Ok(())
    }

    /// Pause the running debuggee; the resulting `stopped` event (reason
    /// `"pause"`) arrives via `poll`.
    pub fn pause(&mut self) -> Result<(), String> {
        let thread_id = self.current_thread_id;
        self.send_request("pause", serde_json::json!({ "threadId": thread_id }))?;
        Ok(())
    }

    fn mark_running(&mut self) {
        if matches!(
            self.state,
            SessionState::Stopped { .. } | SessionState::Initializing
        ) {
            self.state = SessionState::Running;
        }
    }

    // -- queries ------------------------------------------------------------

    /// Fetch the call stack. Sends `threads`; when that response arrives in
    /// `poll`, a `stackTrace` request is sent automatically for the stopped
    /// thread (or the first thread), and its response fills
    /// [`DapSession::stack`].
    pub fn request_stack(&mut self) -> Result<(), String> {
        self.send_request("threads", serde_json::Value::Null)?;
        Ok(())
    }

    /// Fetch variables for a stack frame. Sends `scopes`; when that
    /// response arrives in `poll`, a `variables` request for the first
    /// scope is sent automatically and fills [`DapSession::variables`].
    pub fn request_variables(&mut self, frame_id: i64) -> Result<(), String> {
        self.send_request("scopes", serde_json::json!({ "frameId": frame_id }))?;
        Ok(())
    }

    /// Fetch children of an expandable variable (or a scope) by reference.
    pub fn request_variable_children(&mut self, variables_reference: i64) -> Result<(), String> {
        self.send_request(
            "variables",
            serde_json::json!({ "variablesReference": variables_reference }),
        )?;
        Ok(())
    }

    /// Evaluate an expression in the current frame (REPL context). The
    /// result lands in [`DapSession::last_evaluation`] via `poll`.
    pub fn evaluate(&mut self, expr: &str) -> Result<(), String> {
        let mut args = serde_json::json!({
            "expression": expr,
            "context": "repl",
        });
        if let Some(frame) = self.stack.first() {
            args["frameId"] = serde_json::json!(frame.id);
        }
        self.send_request("evaluate", args)?;
        Ok(())
    }

    /// End the session: send `disconnect` (terminating the debuggee), close
    /// the adapter's stdin, and kill the adapter and any `runInTerminal`
    /// debuggees. Idempotent; safe to call on a failed/terminated session.
    pub fn disconnect(&mut self) {
        if self.stdin.is_some() && self.reader_alive.load(Ordering::SeqCst) {
            // Best effort: a dying adapter may not accept the request, and
            // that must not stop teardown.
            let seq = self.alloc_seq();
            let json = request_json(
                seq,
                "disconnect",
                serde_json::json!({ "terminateDebuggee": true }),
            );
            if let Some(stdin) = self.stdin.as_mut() {
                let _ = stdin.write_all(&dap_frame(&json));
                let _ = stdin.flush();
            }
        }
        self.stdin = None; // Closing stdin is itself an EOF signal.
        self.kill_children();
        self.reader_alive.store(false, Ordering::SeqCst);
        self.pending.clear();
        self.state = SessionState::Terminated;
    }

    fn kill_children(&mut self) {
        for mut debuggee in self.debuggees.drain(..) {
            let _ = debuggee.kill();
            let _ = debuggee.wait();
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    // -- polling / message dispatch -----------------------------------------

    /// Drain every message the adapter has sent since the last poll,
    /// updating session state, and return the user-visible events in order.
    /// Never blocks. Call once per event-loop tick on either surface.
    pub fn poll(&mut self) -> Vec<DapEvent> {
        let mut events = Vec::new();
        loop {
            match self.inbox.try_recv() {
                Ok(ReaderMsg::Frame(json)) => self.handle_frame(&json, &mut events),
                Ok(ReaderMsg::Stderr(line)) => {
                    self.push_output_line(format!("[adapter] {line}"));
                    events.push(DapEvent::new("output", one_line(&line, 240)));
                }
                Ok(ReaderMsg::Eof) => {
                    self.reader_closed = true;
                    self.flush_partial_output();
                    if !matches!(
                        self.state,
                        SessionState::Terminated | SessionState::Failed(_)
                    ) {
                        self.state = SessionState::Terminated;
                        events.push(DapEvent::new(
                            "terminated",
                            "debug adapter closed the connection",
                        ));
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if !self.reader_closed
                        && !matches!(
                            self.state,
                            SessionState::Terminated | SessionState::Failed(_)
                        )
                    {
                        self.reader_closed = true;
                        self.flush_partial_output();
                        self.state = SessionState::Terminated;
                        events.push(DapEvent::new("terminated", "debug adapter exited"));
                    }
                    break;
                }
            }
        }

        // Reap the adapter if it exited without a terminated/exited event
        // (crash, killed externally) so the state never claims Running for
        // a dead process.
        if let Some(child) = self.child.as_mut() {
            if let Ok(Some(status)) = child.try_wait() {
                self.reader_alive.store(false, Ordering::SeqCst);
                if !matches!(
                    self.state,
                    SessionState::Terminated | SessionState::Failed(_)
                ) {
                    self.flush_partial_output();
                    self.state = SessionState::Terminated;
                    events.push(DapEvent::new(
                        "exited",
                        format!("debug adapter exited ({status})"),
                    ));
                }
            }
        }
        events
    }

    fn handle_frame(&mut self, json: &str, events: &mut Vec<DapEvent>) {
        // Reverse requests need their seq/arguments, which parse_message
        // deliberately does not surface, so handle them from the raw JSON.
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(json) {
            if value.get("type").and_then(|v| v.as_str()) == Some("request") {
                self.handle_reverse_request(&value, events);
                return;
            }
        }
        match parse_message(json) {
            Some(DapMessage::Response {
                seq,
                command,
                success,
                body,
                message,
            }) => self.handle_response(seq, &command, success, &body, message, events),
            Some(DapMessage::Event { event, body }) => self.handle_event(&event, &body, events),
            Some(DapMessage::Request { command }) => {
                // Unreachable in practice (handled above), kept for safety.
                events.push(DapEvent::new(
                    "request",
                    format!("adapter request '{command}' ignored"),
                ));
            }
            None => {
                let summary = format!("malformed DAP message ignored: {}", one_line(json, 160));
                self.push_output_line(format!("[dap] {summary}"));
                events.push(DapEvent::new("error", summary));
            }
        }
    }

    fn handle_response(
        &mut self,
        seq: i64,
        command: &str,
        success: bool,
        body: &serde_json::Value,
        message: Option<String>,
        events: &mut Vec<DapEvent>,
    ) {
        if let Ok(seq_u64) = u64::try_from(seq) {
            self.pending.remove(&seq_u64);
        }

        if !success {
            let detail = message
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| "no detail from adapter".to_string());
            let summary = format!("{command} failed: {}", one_line(&detail, 200));
            events.push(DapEvent::new("error", summary.clone()));
            match command {
                // The session cannot proceed past a rejected handshake.
                "initialize" | "launch" | "configurationDone" => {
                    self.state = SessionState::Failed(summary);
                }
                "evaluate" => {
                    self.last_evaluation = Some(format!("error: {detail}"));
                }
                _ => {}
            }
            return;
        }

        match command {
            "initialize" => {
                self.capabilities = Some(body.clone());
                events.push(DapEvent::new("response", "debug adapter initialized"));
            }
            "launch" => {
                events.push(DapEvent::new(
                    "response",
                    format!("launched '{}'", self.config_name),
                ));
            }
            "setBreakpoints" => {
                let (verified, total) = breakpoint_counts(body);
                events.push(DapEvent::new(
                    "response",
                    format!("breakpoints set ({verified}/{total} verified)"),
                ));
            }
            "configurationDone" => {
                if !matches!(
                    self.state,
                    SessionState::Stopped { .. }
                        | SessionState::Terminated
                        | SessionState::Failed(_)
                ) {
                    self.state = SessionState::Running;
                }
                events.push(DapEvent::new(
                    "response",
                    "configuration done; debuggee running",
                ));
            }
            "threads" => {
                self.threads = body
                    .get("threads")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|t| {
                                Some((
                                    t.get("id").and_then(|v| v.as_i64())?,
                                    t.get("name")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("<unnamed>")
                                        .to_string(),
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                // Prefer the stopped thread; fall back to the first thread
                // the adapter reports, then to the conventional main id.
                let thread_id = if self
                    .threads
                    .iter()
                    .any(|(id, _)| *id == self.current_thread_id)
                {
                    self.current_thread_id
                } else if let Some((id, _)) = self.threads.first() {
                    *id
                } else {
                    self.current_thread_id
                };
                self.current_thread_id = thread_id;
                events.push(DapEvent::new(
                    "threads",
                    format!(
                        "{} thread(s); fetching stack for thread {thread_id}",
                        self.threads.len()
                    ),
                ));
                if let Err(e) = self.send_request(
                    "stackTrace",
                    serde_json::json!({
                        "threadId": thread_id,
                        "startFrame": 0,
                        "levels": 100,
                    }),
                ) {
                    events.push(DapEvent::new("error", e));
                }
            }
            "stackTrace" => {
                self.stack = parse_stack_frames(body);
                let top = self
                    .stack
                    .first()
                    .map(|f| match &f.path {
                        Some(path) => format!("{} at {}:{}", f.name, path, f.line + 1),
                        None => f.name.clone(),
                    })
                    .unwrap_or_else(|| "no frames".to_string());
                events.push(DapEvent::new(
                    "stack",
                    format!("call stack: {} frame(s), top: {top}", self.stack.len()),
                ));
            }
            "scopes" => {
                // Auto-chain into the first scope (locals, by convention).
                let first_ref = body
                    .get("scopes")
                    .and_then(|v| v.as_array())
                    .and_then(|scopes| scopes.first())
                    .and_then(|scope| scope.get("variablesReference"))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                if first_ref > 0 {
                    if let Err(e) = self.send_request(
                        "variables",
                        serde_json::json!({ "variablesReference": first_ref }),
                    ) {
                        events.push(DapEvent::new("error", e));
                    }
                } else {
                    self.variables.clear();
                    events.push(DapEvent::new(
                        "variables",
                        "no variable scopes for this frame",
                    ));
                }
            }
            "variables" => {
                self.variables = parse_variables(body);
                events.push(DapEvent::new(
                    "variables",
                    format!("{} variable(s) loaded", self.variables.len()),
                ));
            }
            "evaluate" => {
                let result = body
                    .get("result")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                events.push(DapEvent::new("evaluate", one_line(&result, 240)));
                self.last_evaluation = Some(result);
            }
            "continue" | "next" | "stepIn" | "stepOut" => {
                self.mark_running();
                events.push(DapEvent::new("response", format!("{command} acknowledged")));
            }
            "pause" => {
                events.push(DapEvent::new("response", "pause requested"));
            }
            "disconnect" => {
                self.state = SessionState::Terminated;
                events.push(DapEvent::new("terminated", "disconnected"));
            }
            other => {
                events.push(DapEvent::new("response", format!("{other} succeeded")));
            }
        }
    }

    fn handle_event(&mut self, event: &str, body: &serde_json::Value, events: &mut Vec<DapEvent>) {
        match event {
            "initialized" => {
                if !matches!(
                    self.state,
                    SessionState::Stopped { .. }
                        | SessionState::Terminated
                        | SessionState::Failed(_)
                ) {
                    self.state = SessionState::Running;
                }
                events.push(DapEvent::new("initialized", "adapter ready (initialized)"));
            }
            "stopped" => {
                let thread_id = body
                    .get("threadId")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(self.current_thread_id);
                let reason = body
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("stopped")
                    .to_string();
                let detail = body
                    .get("text")
                    .and_then(|v| v.as_str())
                    .or_else(|| body.get("description").and_then(|v| v.as_str()))
                    .unwrap_or_default();
                self.current_thread_id = thread_id;
                // A new stop invalidates the previous stack/variables.
                self.stack.clear();
                self.variables.clear();
                self.state = SessionState::Stopped {
                    thread_id,
                    reason: reason.clone(),
                };
                let summary = if detail.is_empty() {
                    format!("stopped ({reason}) on thread {thread_id}")
                } else {
                    format!(
                        "stopped ({reason}) on thread {thread_id}: {}",
                        one_line(detail, 200)
                    )
                };
                events.push(DapEvent::new("stopped", summary));
            }
            "continued" => {
                let thread_id = body.get("threadId").and_then(|v| v.as_i64());
                let all = body
                    .get("allThreadsContinued")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                if all || thread_id == Some(self.current_thread_id) {
                    self.mark_running();
                }
                events.push(DapEvent::new("continued", "execution continued"));
            }
            "terminated" => {
                self.flush_partial_output();
                self.state = SessionState::Terminated;
                events.push(DapEvent::new("terminated", "debuggee terminated"));
            }
            "exited" => {
                self.flush_partial_output();
                let code = body.get("exitCode").and_then(|v| v.as_i64());
                self.state = SessionState::Terminated;
                events.push(DapEvent::new(
                    "exited",
                    match code {
                        Some(code) => format!("debuggee exited with code {code}"),
                        None => "debuggee exited".to_string(),
                    },
                ));
            }
            "output" => {
                let text = body
                    .get("output")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                if !text.is_empty() {
                    self.push_output_text(text);
                    events.push(DapEvent::new("output", one_line(text, 240)));
                }
            }
            "thread" => {
                let reason = body
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("changed");
                let id = body.get("threadId").and_then(|v| v.as_i64()).unwrap_or(0);
                events.push(DapEvent::new("thread", format!("thread {id} {reason}")));
            }
            "breakpoint" => {
                let reason = body
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("changed");
                let verified = body
                    .get("breakpoint")
                    .and_then(|b| b.get("verified"))
                    .and_then(|v| v.as_bool());
                events.push(DapEvent::new(
                    "breakpoint",
                    match verified {
                        Some(v) => format!("breakpoint {reason} (verified: {v})"),
                        None => format!("breakpoint {reason}"),
                    },
                ));
            }
            "process" => {
                let name = body
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("<unnamed>");
                events.push(DapEvent::new("process", format!("process started: {name}")));
            }
            other => {
                events.push(DapEvent::new(other, format!("adapter event '{other}'")));
            }
        }
    }

    /// Answer an adapter -> client reverse request. `runInTerminal` spawns
    /// the requested process; everything else gets a failure response so the
    /// adapter is never left waiting on us.
    fn handle_reverse_request(&mut self, value: &serde_json::Value, events: &mut Vec<DapEvent>) {
        let request_seq = value.get("seq").and_then(|v| v.as_i64()).unwrap_or(0);
        let command = value
            .get("command")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let args = value
            .get("arguments")
            .cloned()
            .unwrap_or(serde_json::Value::Null);

        let (success, body, message) = if command == "runInTerminal" {
            match self.spawn_run_in_terminal(&args) {
                Ok(pid) => (true, serde_json::json!({ "processId": pid }), None),
                Err(e) => (false, serde_json::Value::Null, Some(e)),
            }
        } else {
            (
                false,
                serde_json::Value::Null,
                Some(format!("term-ed does not support '{command}' requests")),
            )
        };

        events.push(DapEvent::new(
            "request",
            if success {
                format!("adapter request '{command}' handled")
            } else {
                format!(
                    "adapter request '{command}' refused: {}",
                    message.as_deref().unwrap_or("unsupported")
                )
            },
        ));

        let mut response = serde_json::json!({
            "seq": self.alloc_seq(),
            "type": "response",
            "request_seq": request_seq,
            "command": command,
            "success": success,
        });
        if !body.is_null() {
            response["body"] = body;
        }
        if let Some(message) = message {
            response["message"] = serde_json::Value::String(message);
        }
        if let Some(stdin) = self.stdin.as_mut() {
            let _ = stdin.write_all(&dap_frame(&response.to_string()));
            let _ = stdin.flush();
        }
    }

    fn spawn_run_in_terminal(&mut self, args: &serde_json::Value) -> Result<u32, String> {
        let argv: Vec<String> = args
            .get("args")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        if argv.is_empty() {
            return Err("runInTerminal request had no command".to_string());
        }
        let mut command = Command::new(&argv[0]);
        command
            .args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(cwd) = args.get("cwd").and_then(|v| v.as_str()) {
            if !cwd.is_empty() {
                command.current_dir(cwd);
            }
        }
        if let Some(env) = args.get("env").and_then(|v| v.as_object()) {
            for (key, value) in env {
                match value.as_str() {
                    Some(value) => {
                        command.env(key, value);
                    }
                    // DAP: a null env value means "remove from environment".
                    None if value.is_null() => {
                        command.env_remove(key);
                    }
                    None => {}
                }
            }
        }
        let child = command
            .spawn()
            .map_err(|e| format!("cannot run '{}' in terminal: {e}", argv.join(" ")))?;
        let pid = child.id();
        self.debuggees.push(child);
        Ok(pid)
    }

    // -- output log ---------------------------------------------------------

    /// Append a chunk of debuggee output, reassembling lines split across
    /// chunk boundaries. A trailing partial line is held until its newline
    /// arrives or the session ends.
    fn push_output_text(&mut self, text: &str) {
        self.partial_output.push_str(text);
        while let Some(pos) = self.partial_output.find('\n') {
            let line: String = self.partial_output.drain(..=pos).collect();
            self.push_output_line(line.trim_end_matches(['\r', '\n']).to_string());
        }
    }

    fn flush_partial_output(&mut self) {
        if !self.partial_output.is_empty() {
            let line = std::mem::take(&mut self.partial_output);
            self.push_output_line(line.trim_end_matches(['\r', '\n']).to_string());
        }
    }

    fn push_output_line(&mut self, line: String) {
        self.output_log.push(line);
        if self.output_log.len() > MAX_OUTPUT_LINES {
            let excess = self.output_log.len() - MAX_OUTPUT_LINES;
            self.output_log.drain(..excess);
        }
    }

    // -- wire plumbing ------------------------------------------------------

    fn alloc_seq(&mut self) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        seq
    }

    /// Send a request built from `command` + `arguments`; returns its seq.
    fn send_request(&mut self, command: &str, arguments: serde_json::Value) -> Result<u64, String> {
        let seq = self.alloc_seq();
        let json = request_json(seq, command, arguments);
        self.write_json(&json, seq, command)?;
        Ok(seq)
    }

    /// Write one framed request and register it as pending. On write failure
    /// the session is marked failed (the pipe is gone; nothing further can
    /// be sent) and the pending entry is rolled back.
    fn write_json(&mut self, json: &str, seq: u64, command: &str) -> Result<(), String> {
        self.pending.insert(seq, command.to_string());
        let result = match self.stdin.as_mut() {
            Some(stdin) => stdin
                .write_all(&dap_frame(json))
                .and_then(|()| stdin.flush()),
            None => {
                return {
                    self.pending.remove(&seq);
                    Err(format!(
                        "cannot send '{command}': debug adapter is not connected"
                    ))
                };
            }
        };
        match result {
            Ok(()) => Ok(()),
            Err(e) => {
                self.pending.remove(&seq);
                let summary = format!("cannot send '{command}' to debug adapter: {e}");
                if !matches!(self.state, SessionState::Terminated) {
                    self.state = SessionState::Failed(summary.clone());
                }
                Err(summary)
            }
        }
    }
}

impl Drop for DapSession {
    fn drop(&mut self) {
        // Never leak an adapter (or debuggee) process. Closing stdin first
        // gives well-behaved adapters a chance to exit on EOF before the
        // kill lands.
        self.stdin = None;
        self.kill_children();
    }
}

/// `(verified, total)` breakpoint counts from a `setBreakpoints` body.
fn breakpoint_counts(body: &serde_json::Value) -> (usize, usize) {
    let Some(bps) = body.get("breakpoints").and_then(|v| v.as_array()) else {
        return (0, 0);
    };
    let verified = bps
        .iter()
        .filter(|b| b.get("verified").and_then(|v| v.as_bool()).unwrap_or(false))
        .count();
    (verified, bps.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn config() -> LaunchConfig {
        LaunchConfig {
            name: "Debug app".to_string(),
            program: "/proj/app.py".to_string(),
            args: vec!["--port".to_string(), "8080".to_string()],
            cwd: None,
            stop_on_entry: true,
            env: vec![("RUST_LOG".to_string(), "debug".to_string())],
        }
    }

    /// A session with no adapter process, for exercising message dispatch.
    fn detached() -> DapSession {
        let (_tx, rx) = mpsc::channel::<ReaderMsg>();
        DapSession {
            child: None,
            stdin: None,
            debuggees: Vec::new(),
            inbox: rx,
            reader_alive: Arc::new(AtomicBool::new(false)),
            reader_closed: true,
            state: SessionState::Initializing,
            next_seq: 1,
            pending: HashMap::new(),
            config_name: "test".to_string(),
            capabilities: None,
            current_thread_id: 1,
            threads: Vec::new(),
            stack: Vec::new(),
            variables: Vec::new(),
            last_evaluation: None,
            output_log: Vec::new(),
            partial_output: String::new(),
        }
    }

    #[test]
    fn frame_reader_handles_partial_and_coalesced_frames() {
        let mut reader = FrameReader::new();
        let framed = dap_frame(r#"{"seq":1}"#);
        // Byte-at-a-time delivery (split header, split body).
        let mut out = Vec::new();
        for byte in &framed {
            out.extend(reader.push(&[*byte]));
        }
        assert_eq!(out, vec![r#"{"seq":1}"#.to_string()]);
        assert!(reader.buffer.is_empty());

        // Two frames coalesced into one chunk, plus a trailing partial.
        let mut chunk = dap_frame(r#"{"a":1}"#);
        chunk.extend_from_slice(&dap_frame(r#"{"b":2}"#));
        let third = dap_frame(r#"{"c":3}"#);
        chunk.extend_from_slice(&third[..10]);
        assert_eq!(
            reader.push(&chunk),
            vec![r#"{"a":1}"#.to_string(), r#"{"b":2}"#.to_string()]
        );
        assert_eq!(reader.push(&third[10..]), vec![r#"{"c":3}"#.to_string()]);
    }

    #[test]
    fn frame_reader_counts_unicode_bytes_not_chars() {
        let json = r#"{"output":"héllo → ✓"}"#;
        let framed = dap_frame(json);
        let mut reader = FrameReader::new();
        // Split mid-body; Content-Length counts bytes, so the frame must
        // not complete until every byte of the multi-byte characters lands.
        let split = framed.len() - 12;
        assert!(reader.push(&framed[..split]).is_empty());
        assert_eq!(reader.push(&framed[split..]), vec![json.to_string()]);
    }

    #[test]
    fn frame_reader_resyncs_past_corrupt_headers() {
        let mut reader = FrameReader::new();
        let mut chunk = b"Content-Length: nope\r\n\r\n".to_vec();
        chunk.extend_from_slice(&dap_frame(r#"{"ok":true}"#));
        assert_eq!(reader.push(&chunk), vec![r#"{"ok":true}"#.to_string()]);

        // Extra headers and case-insensitive names are accepted.
        let ok = b"content-length: 2\r\nContent-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n{}";
        assert_eq!(reader.push(ok), vec!["{}".to_string()]);
    }

    #[test]
    fn parse_message_response_uses_request_seq() {
        let msg = parse_message(
            r#"{"seq":99,"type":"response","request_seq":3,"command":"launch","success":false,"message":"boom","body":{"x":1}}"#,
        )
        .expect("parses");
        match msg {
            DapMessage::Response {
                seq,
                command,
                success,
                body,
                message,
            } => {
                assert_eq!(seq, 3, "seq correlates with the pending request");
                assert_eq!(command, "launch");
                assert!(!success);
                assert_eq!(body["x"], 1);
                assert_eq!(message.as_deref(), Some("boom"));
            }
            other => panic!("expected response, got {other:?}"),
        }
    }

    #[test]
    fn parse_message_event_request_and_garbage() {
        match parse_message(r#"{"seq":1,"type":"event","event":"stopped","body":{"threadId":7}}"#) {
            Some(DapMessage::Event { event, body }) => {
                assert_eq!(event, "stopped");
                assert_eq!(body["threadId"], 7);
            }
            other => panic!("expected event, got {other:?}"),
        }
        match parse_message(r#"{"seq":2,"type":"request","command":"runInTerminal"}"#) {
            Some(DapMessage::Request { command }) => assert_eq!(command, "runInTerminal"),
            other => panic!("expected request, got {other:?}"),
        }
        assert_eq!(parse_message("not json"), None);
        assert_eq!(parse_message("[1,2]"), None);
        assert_eq!(parse_message(r#"{"type":"mystery"}"#), None);
        assert_eq!(parse_message(r#"{"type":"event"}"#), None);
    }

    #[test]
    fn adapter_for_program_known_and_unknown() {
        assert_eq!(
            adapter_for_program("/proj/app.py"),
            Some(vec![
                "python3".to_string(),
                "-m".to_string(),
                "debugpy.adapter".to_string()
            ])
        );
        assert_eq!(
            adapter_for_program("src/main.rs"),
            Some(vec!["lldb-dap".to_string()])
        );
        assert_eq!(
            adapter_for_program("main.go"),
            Some(vec!["dlv".to_string(), "dap".to_string()])
        );
        assert_eq!(
            adapter_for_program("Program.cs"),
            Some(vec![
                "netcoredbg".to_string(),
                "--interpreter=vscode".to_string()
            ])
        );
        // js-debug is not a standalone PATH binary; node --inspect is not DAP.
        assert_eq!(adapter_for_program("app.js"), None);
        assert_eq!(adapter_for_program("app.ts"), None);
        assert_eq!(adapter_for_program("notes.txt"), None);
        assert_eq!(adapter_for_program("/bin/ls"), None);
    }

    #[test]
    fn launch_arguments_shape_and_cwd_fallback() {
        let args = launch_arguments(&config(), Path::new("/fallback"));
        assert_eq!(args["program"], "/proj/app.py");
        assert_eq!(args["args"][0], "--port");
        assert_eq!(args["cwd"], "/fallback");
        assert_eq!(args["env"]["RUST_LOG"], "debug");
        assert_eq!(args["stopOnEntry"], true);
        assert_eq!(args["request"], "launch");

        let mut cfg = config();
        cfg.cwd = Some("/explicit".to_string());
        let args = launch_arguments(&cfg, Path::new("/fallback"));
        assert_eq!(args["cwd"], "/explicit");
    }

    #[test]
    fn parse_stack_frames_converts_to_zero_based() {
        let body = serde_json::json!({
            "stackFrames": [
                { "id": 10, "name": "main", "source": { "path": "/a.rs" }, "line": 42, "column": 5 },
                { "id": 11, "name": "native", "line": 1, "column": 1 },
                { "name": "missing id is skipped" }
            ]
        });
        let frames = parse_stack_frames(&body);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].line, 41);
        assert_eq!(frames[0].column, 4);
        assert_eq!(frames[0].path.as_deref(), Some("/a.rs"));
        assert_eq!(frames[1].path, None);
        assert_eq!(frames[1].line, 0);
        assert!(parse_stack_frames(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn parse_variables_reads_type_and_reference() {
        let body = serde_json::json!({
            "variables": [
                { "name": "x", "value": "3", "type": "i32", "variablesReference": 0 },
                { "name": "items", "value": "Vec", "variablesReference": 1001 },
                { "value": "nameless is skipped" }
            ]
        });
        let vars = parse_variables(&body);
        assert_eq!(vars.len(), 2);
        assert_eq!(vars[0].ty, "i32");
        assert_eq!(vars[1].variables_reference, 1001);
        assert_eq!(vars[1].ty, "");
    }

    #[test]
    fn stopped_event_sets_state_and_clears_stale_stack() {
        let mut session = detached();
        session.stack = vec![StackFrame {
            id: 1,
            name: "old".to_string(),
            path: None,
            line: 0,
            column: 0,
        }];
        let mut events = Vec::new();
        session.handle_frame(
            r#"{"seq":1,"type":"event","event":"stopped","body":{"reason":"breakpoint","threadId":7}}"#,
            &mut events,
        );
        assert_eq!(
            session.state(),
            &SessionState::Stopped {
                thread_id: 7,
                reason: "breakpoint".to_string()
            }
        );
        assert_eq!(session.current_thread_id, 7);
        assert!(session.stack().is_empty(), "stale stack cleared on stop");
        assert_eq!(events[0].kind, "stopped");

        // initialized must not override a stopped state.
        session.handle_frame(
            r#"{"seq":2,"type":"event","event":"initialized","body":{}}"#,
            &mut events,
        );
        assert!(matches!(session.state(), SessionState::Stopped { .. }));

        // continued resumes.
        session.handle_frame(
            r#"{"seq":3,"type":"event","event":"continued","body":{"threadId":7,"allThreadsContinued":true}}"#,
            &mut events,
        );
        assert_eq!(session.state(), &SessionState::Running);
    }

    #[test]
    fn output_events_reassemble_lines_and_cap_log() {
        let mut session = detached();
        let mut events = Vec::new();
        session.handle_frame(
            r#"{"seq":1,"type":"event","event":"output","body":{"category":"stdout","output":"hel"}}"#,
            &mut events,
        );
        assert!(session.output_log().is_empty(), "partial line held");
        session.handle_frame(
            r#"{"seq":2,"type":"event","event":"output","body":{"category":"stdout","output":"lo\nworld\n"}}"#,
            &mut events,
        );
        assert_eq!(
            session.output_log(),
            vec!["hello".to_string(), "world".to_string()].as_slice()
        );

        for i in 0..(MAX_OUTPUT_LINES + 25) {
            session.push_output_line(format!("line {i}"));
        }
        assert_eq!(session.output_log().len(), MAX_OUTPUT_LINES);
        assert_eq!(
            session.output_log().last().map(|s| s.as_str()),
            Some(format!("line {}", MAX_OUTPUT_LINES + 24).as_str())
        );
    }

    #[test]
    fn failed_launch_response_fails_session() {
        let mut session = detached();
        session.pending.insert(2, "launch".to_string());
        let mut events = Vec::new();
        session.handle_frame(
            r#"{"seq":5,"type":"response","request_seq":2,"command":"launch","success":false,"message":"program not found"}"#,
            &mut events,
        );
        match session.state() {
            SessionState::Failed(msg) => assert!(msg.contains("program not found")),
            other => panic!("expected Failed, got {other:?}"),
        }
        assert_eq!(session.pending.len(), 0);
        assert_eq!(events[0].kind, "error");
    }

    #[test]
    fn evaluate_response_stores_result() {
        let mut session = detached();
        let mut events = Vec::new();
        session.handle_frame(
            r#"{"seq":5,"type":"response","request_seq":1,"command":"evaluate","success":true,"body":{"result":"42","variablesReference":0}}"#,
            &mut events,
        );
        assert_eq!(session.last_evaluation(), Some("42"));
        assert_eq!(events[0].kind, "evaluate");
    }

    #[test]
    fn terminated_and_exited_events_end_session() {
        let mut session = detached();
        let mut events = Vec::new();
        session.handle_frame(
            r#"{"seq":1,"type":"event","event":"exited","body":{"exitCode":3}}"#,
            &mut events,
        );
        assert_eq!(session.state(), &SessionState::Terminated);
        assert!(events[0].summary.contains("code 3"));
        assert!(!session.is_alive());
    }

    #[test]
    fn launch_rejects_empty_adapter_and_program() {
        let store = BreakpointStore::default();
        let cwd: PathBuf = std::env::temp_dir();
        assert!(DapSession::launch(&[], &config(), &store, &cwd).is_err());
        let mut cfg = config();
        cfg.program = "  ".to_string();
        assert!(DapSession::launch(&["lldb-dap".to_string()], &cfg, &store, &cwd).is_err());
    }

    #[test]
    fn launch_missing_adapter_binary_errors() {
        let store = BreakpointStore::default();
        let cwd: PathBuf = std::env::temp_dir();
        let err = DapSession::launch(
            &["term-ed-no-such-adapter-binary".to_string()],
            &config(),
            &store,
            &cwd,
        )
        .err()
        .expect("missing adapter must error");
        assert!(err.contains("cannot start debug adapter"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn launch_adapter_that_exits_immediately_terminates() {
        // `true` exits at once without speaking DAP: the session must notice
        // EOF/exit via poll and land in Terminated, never hang or panic.
        // (Opening writes may race the exit; either launch errors on the
        // broken pipe or the session terminates on poll — both are honest.)
        let store = BreakpointStore::default();
        let cwd: PathBuf = std::env::temp_dir();
        match DapSession::launch(&["true".to_string()], &config(), &store, &cwd) {
            Err(_) => {}
            Ok(mut session) => {
                for _ in 0..200 {
                    session.poll();
                    if matches!(session.state(), SessionState::Terminated) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                assert_eq!(session.state(), &SessionState::Terminated);
                assert!(!session.is_alive());
                session.disconnect(); // idempotent on a dead session
            }
        }
    }
}

// ---------------------------------------------------------------------------
// UE-274/UE-281 (round 40): js-debug discovery for JS/TS.
// Microsoft's vscode-js-debug ships `dapDebugServer.js`, a TCP DAP
// server run as `node dapDebugServer.js <port> <host>` — there is no
// stdio mode and `node --inspect` speaks CDP, not DAP, which is why
// `adapter_for_program` returns None for .js/.ts and
// `DapSession::launch_js_debug` exists as the TCP path.
// ---------------------------------------------------------------------------

/// A discovered js-debug adapter: the `node` binary and the
/// `dapDebugServer.js` script, plus where it was found (for status
/// reporting — discovery must never be a black box).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsDebugAdapter {
    pub node: PathBuf,
    pub server_script: PathBuf,
    pub source: &'static str,
}

impl JsDebugAdapter {
    /// Argv to start the adapter server on `port` (loopback only).
    pub fn server_argv(&self, port: u16) -> Vec<String> {
        vec![
            self.node.display().to_string(),
            self.server_script.display().to_string(),
            port.to_string(),
            "127.0.0.1".to_string(),
        ]
    }
}

/// First executable named `name` in `path_var` (a PATH string), if any.
fn find_on_path(path_var: &str, name: &str) -> Option<PathBuf> {
    for dir in std::env::split_paths(path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        // Windows-style executable suffixes, harmless elsewhere.
        for ext in ["exe", "cmd", "bat"] {
            let candidate = dir.join(format!("{name}.{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// `dapDebugServer.js` under an extensions directory whose entries are
/// versioned (`ms-vscode.js-debug-<version>/...`): newest by name wins.
fn js_debug_in_extensions(extensions_dir: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    // Bundled (unversioned) layout first.
    let bundled = extensions_dir
        .join("ms-vscode.js-debug")
        .join("src")
        .join("dapDebugServer.js");
    if bundled.is_file() {
        candidates.push(bundled);
    }
    if let Ok(entries) = std::fs::read_dir(extensions_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("ms-vscode.js-debug") {
                let script = entry.path().join("src").join("dapDebugServer.js");
                if script.is_file() {
                    candidates.push(script);
                }
            }
        }
    }
    candidates.sort();
    candidates.pop()
}

/// Discovery with injected environment, for tests: `override_script`
/// is `$TERM_ED_JS_DEBUG_SERVER`, `path_var` is `$PATH`, `home` is
/// `$HOME`. Search order: explicit override, PATH-adjacent installs
/// (a `dapDebugServer.js` or `js-debug/` tree beside a PATH entry),
/// VS Code / Cursor / VSCodium extensions under home, Mason
/// (nvim) packages, then system VS Code installs. Returns `None`
/// unless both the script and a `node` binary exist — a script
/// without node cannot run, and claiming otherwise would be a lie.
pub fn discover_js_debug_adapter_in(
    override_script: Option<&str>,
    path_var: &str,
    home: Option<&Path>,
) -> Option<JsDebugAdapter> {
    let node = find_on_path(path_var, "node").or_else(|| find_on_path(path_var, "nodejs"))?;

    if let Some(script) = override_script.filter(|s| !s.trim().is_empty()) {
        let script = PathBuf::from(script.trim());
        if script.is_file() {
            return Some(JsDebugAdapter {
                node,
                server_script: script,
                source: "TERM_ED_JS_DEBUG_SERVER",
            });
        }
        // A set-but-wrong override falls through to discovery rather
        // than hard-failing; the source label keeps it visible.
    }

    // PATH-adjacent: `js-debug-adapter` wrappers (Mason-style) sit
    // beside ../packages/js-debug-adapter/js-debug/src/...; also a
    // bare dapDebugServer.js on PATH.
    for dir in std::env::split_paths(path_var) {
        for rel in [
            "dapDebugServer.js",
            "../packages/js-debug-adapter/js-debug/src/dapDebugServer.js",
            "../lib/js-debug/src/dapDebugServer.js",
        ] {
            let script = dir.join(rel);
            if script.is_file() {
                return Some(JsDebugAdapter {
                    node,
                    server_script: script,
                    source: "PATH",
                });
            }
        }
    }

    if let Some(home) = home {
        for (rel, source) in [
            (".vscode/extensions", "VS Code extensions"),
            (".vscode-insiders/extensions", "VS Code Insiders extensions"),
            (".cursor/extensions", "Cursor extensions"),
            (".config/Code/User/../../.vscode/extensions", "VS Code extensions"),
            (
                ".local/share/nvim/mason/packages/js-debug-adapter",
                "Mason js-debug-adapter",
            ),
        ] {
            let base = home.join(rel);
            let script = if rel.ends_with("js-debug-adapter") {
                let s = base.join("js-debug/src/dapDebugServer.js");
                s.is_file().then_some(s)
            } else {
                js_debug_in_extensions(&base)
            };
            if let Some(server_script) = script {
                return Some(JsDebugAdapter {
                    node,
                    server_script,
                    source,
                });
            }
        }
    }

    for base in [
        "/usr/share/code/resources/app/extensions",
        "/opt/visual-studio-code/resources/app/extensions",
        "/usr/lib/code/resources/app/extensions",
        "/snap/code/current/usr/share/code/resources/app/extensions",
    ] {
        if let Some(server_script) = js_debug_in_extensions(Path::new(base)) {
            return Some(JsDebugAdapter {
                node,
                server_script,
                source: "system VS Code",
            });
        }
    }
    None
}

/// Discover js-debug from the real environment.
pub fn discover_js_debug_adapter() -> Option<JsDebugAdapter> {
    let override_script = std::env::var("TERM_ED_JS_DEBUG_SERVER").ok();
    let path_var = std::env::var("PATH").unwrap_or_default();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    discover_js_debug_adapter_in(
        override_script.as_deref(),
        &path_var,
        home.as_deref(),
    )
}

/// True for programs js-debug can debug (JS/TS family).
pub fn is_js_debug_program(program: &str) -> bool {
    matches!(
        Path::new(program)
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
            .as_str(),
        "js" | "mjs" | "cjs" | "ts" | "mts" | "cts" | "jsx" | "tsx"
    )
}

/// `launch` arguments in js-debug's dialect (`type: "pwa-node"`).
/// `console: "integratedTerminal"` + `internalConsoleOptions:
/// "neverOpen"` keep output flowing as DAP `output` events into the
/// session log instead of opening an external terminal.
pub fn js_launch_arguments(config: &LaunchConfig, cwd: &Path) -> serde_json::Value {
    let env: serde_json::Map<String, serde_json::Value> = config
        .env
        .iter()
        .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
        .collect();
    serde_json::json!({
        "name": config.name,
        "type": "pwa-node",
        "request": "launch",
        "program": config.program,
        "args": config.args,
        "cwd": config.cwd.clone().unwrap_or_else(|| cwd.display().to_string()),
        "env": env,
        "stopOnEntry": config.stop_on_entry,
        "console": "integratedTerminal",
        "internalConsoleOptions": "neverOpen",
        "skipFiles": ["<node_internals>/**"],
        "sourceMaps": true,
    })
}

#[cfg(test)]
mod tests_r40_js_debug {
    use super::*;

    fn fake_tree(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "termed-jsdbg-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn discovery_override_extensions_and_honest_none() {
        let dir = fake_tree("disc");
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("node"), "#!/bin/sh\n").unwrap();
        let path_var = bin.display().to_string();

        // Nothing installed: honest None.
        assert!(discover_js_debug_adapter_in(None, &path_var, Some(&dir)).is_none());
        // No node on PATH: also None even with a script present.
        let script = dir.join("dapDebugServer.js");
        std::fs::write(&script, "// adapter").unwrap();
        assert!(
            discover_js_debug_adapter_in(
                Some(script.to_str().unwrap()),
                "/nonexistent",
                Some(&dir)
            )
            .is_none()
        );

        // Explicit override wins and is labelled.
        let found = discover_js_debug_adapter_in(
            Some(script.to_str().unwrap()),
            &path_var,
            Some(&dir),
        )
        .expect("override discovered");
        assert_eq!(found.source, "TERM_ED_JS_DEBUG_SERVER");
        assert_eq!(
            found.server_argv(8123),
            vec![
                bin.join("node").display().to_string(),
                script.display().to_string(),
                "8123".to_string(),
                "127.0.0.1".to_string()
            ]
        );

        // VS Code extensions layout, newest version wins.
        let ext = dir.join(".vscode/extensions");
        for version in ["ms-vscode.js-debug-1.90.0", "ms-vscode.js-debug-1.96.0"] {
            let src = ext.join(version).join("src");
            std::fs::create_dir_all(&src).unwrap();
            std::fs::write(src.join("dapDebugServer.js"), "// adapter").unwrap();
        }
        let found =
            discover_js_debug_adapter_in(None, &path_var, Some(&dir)).expect("extensions");
        assert_eq!(found.source, "VS Code extensions");
        assert!(found
            .server_script
            .display()
            .to_string()
            .contains("1.96.0"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn js_launch_arguments_and_program_detection() {
        assert!(is_js_debug_program("src/app.ts"));
        assert!(is_js_debug_program("app.mjs"));
        assert!(!is_js_debug_program("app.py"));
        // stdio adapter table still honestly returns None for JS:
        // js-debug is TCP-only and goes through launch_js_debug.
        assert_eq!(adapter_for_program("app.js"), None);

        let config = LaunchConfig {
            name: "Debug TS".to_string(),
            program: "/proj/app.ts".to_string(),
            args: vec!["--port".to_string()],
            cwd: None,
            stop_on_entry: false,
            env: vec![("NODE_ENV".to_string(), "dev".to_string())],
        };
        let args = js_launch_arguments(&config, Path::new("/proj"));
        assert_eq!(args["type"], "pwa-node");
        assert_eq!(args["request"], "launch");
        assert_eq!(args["program"], "/proj/app.ts");
        assert_eq!(args["cwd"], "/proj");
        assert_eq!(args["env"]["NODE_ENV"], "dev");
        assert_eq!(args["console"], "integratedTerminal");
    }
}
