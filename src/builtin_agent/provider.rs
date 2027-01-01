use super::*;

pub(super) fn http() -> ureq::Agent {
    let mut cfg = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(20)))
        // Idle bound per read, not a total: a total cut every reply still
        // streaming at the deadline. Chat calls override it from config.
        .timeout_per_read(Some(Duration::from_secs(60)))
        // Model rounds are seconds apart; a pooled socket the server has since
        // dropped fails the next POST with a reset (os error 10054).
        .max_idle_connections(0)
        .user_agent(concat!("termed/", env!("CARGO_PKG_VERSION")));
    // Bundled Mozilla roots work everywhere (incl. Android). If the system
    // points at its own bundle (corporate/MITM proxies), trust that instead.
    if let Ok(path) = std::env::var("SSL_CERT_FILE")
        && let Ok(pem) = std::fs::read(&path)
    {
        let certs: Vec<_> = ureq::tls::parse_pem(&pem)
            .filter_map(|i| match i {
                Ok(ureq::tls::PemItem::Certificate(c)) => Some(c.to_owned()),
                _ => None,
            })
            .collect();
        if !certs.is_empty() {
            cfg = cfg.tls_config(
                ureq::tls::TlsConfig::builder()
                    .root_certs(ureq::tls::RootCerts::new_with_certs(&certs))
                    .build(),
            );
        }
    }
    cfg.build().new_agent()
}

/// Discover a model on a custom server without sending credentials on redirects.
pub(super) fn custom_models(http: &ureq::Agent, options: &AgentConfig) -> Result<Vec<(String, String)>, Step> {
    let endpoint = crate::provider::endpoint(options);
    let key = crate::provider::authorization(options, &endpoint)
        .map_err(|e| Step::Failed(e, Some(401)))?;
    let mut request = http
        .get(format!("{endpoint}/models"))
        .config()
        .timeout_per_call(Some(Duration::from_secs(15)))
        .build();
    if let Some(key) = &key {
        request = request.header("Authorization", format!("Bearer {}", key.expose()));
    }
    let fail = |detail: &str, status| {
        Step::Failed(
            format!(
                "Could not discover a model from /models ({detail}). Check the API base URL and server, or set Model explicitly."
            ),
            status,
        )
    };
    let response = request
        .call()
        .map_err(|_| fail("connection failed", None))?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(fail(&format!("HTTP {status}"), Some(status)));
    }
    let mut data = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(1024 * 1024 + 1)
        .read_to_end(&mut data)
        .map_err(|_| fail("could not read response", None))?;
    if data.len() > 1024 * 1024 {
        return Err(fail("model list exceeds 1 MiB", None));
    }
    let list: Value =
        serde_json::from_slice(&data).map_err(|_| fail("invalid model list", None))?;
    let models: Vec<_> = list
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|model| model.get("id").and_then(Value::as_str))
        .filter(|id| !id.trim().is_empty())
        .take(256)
        .map(|id| (id.to_owned(), id.to_owned()))
        .collect();
    if models.is_empty() {
        return Err(fail("no models advertised", None));
    }
    Ok(models)
}

/// Whether a cognition endpoint is loopback-only. CX-15 inspects personal
/// data, so a remote provider must never receive it implicitly. The transport
/// owns the strict authority parser; this wrapper also protects model discovery.
pub(super) fn is_loopback_cognition_endpoint(endpoint: &str) -> bool {
    crate::ai::cognition_http::is_loopback_cognition_endpoint(endpoint)
}

pub(super) fn tools_schema(options: &AgentConfig) -> Value {
    let cognition_operations = crate::ai::CognitionOperation::ALL
        .iter()
        .map(|operation| json!(operation.id()))
        .collect::<Vec<_>>();
    let f = |name: &str, desc: &str, props: Value, req: &[&str]| {
        json!({"type":"function","function":{"name":name,"description":desc,
            "parameters":{"type":"object","properties":props,"required":req}}})
    };
    let mut tools = vec![
        f(
            "list_files",
            "List files in a directory of the project (recursive, respects .gitignore). Always use this instead of shell `ls` or `find`.",
            json!({"path":{"type":"string","description":"Directory relative to the project root; default '.'"},"extension":{"type":"string","description":"Optional file extension filter, e.g. 'rs' (no dot)"}}),
            &[],
        ),
        f(
            "read_file",
            "Read a text file from disk. Optionally a line range (1-based, inclusive). Always use this instead of shell `cat`/`head`/`tail`, and always read a file before calling edit_file.",
            json!({"path":{"type":"string"},"start_line":{"type":"integer"},"end_line":{"type":"integer"},"outline":{"type":"boolean","description":"Return only declaration lines (symbol map) instead of file contents"}}),
            &["path"],
        ),
        f(
            "read_files",
            "Read several text files in one call (up to 8 paths), each under its own === path === header, sharing one 60k character budget. Prefer this over repeated read_file calls when you need whole small files for comparison or planning; use read_file with line ranges for large files.",
            json!({"paths":{"type":"array","items":{"type":"string"}},"start_line":{"type":"integer"},"end_line":{"type":"integer"}}),
            &["paths"],
        ),
        f(
            "search",
            "Search file contents with a regular expression. Returns file:line: text. Set count_only for per-file hit counts when scoping a large search. Always use this instead of shell `grep` or `rg`.",
            json!({"pattern":{"type":"string"},"path":{"type":"string","description":"Directory to search; default '.'"},"count_only":{"type":"boolean","description":"Return per-file match counts instead of matching lines"}}),
            &["pattern"],
        ),
        f(
            "edit_file",
            "Replace old_text with new_text in a file. old_text must match exactly once; copy exact lines from read_file and include 2-3 surrounding context lines to make it unique. Always use this instead of `sed` or `awk`.",
            json!({"path":{"type":"string"},"old_text":{"type":"string"},"new_text":{"type":"string"}}),
            &["path", "old_text", "new_text"],
        ),
        f(
            "write_file",
            "Create a new text file or overwrite an existing text file completely. Parent directories are created automatically, so you can create files, folders and whole programs (any language, multi-file projects included) this way. Keep content to at most ~6,000 characters per call: for a larger file, write the first chunk with write_file and add the rest with append_file, one chunk per call.",
            json!({"path":{"type":"string"},"content":{"type":"string"}}),
            &["path", "content"],
        ),
        f(
            "append_file",
            "Append content to the end of an existing text file, exactly as given (no newline is added). Use it to build a large file in chunks of at most ~6,000 characters: write_file for the first chunk, append_file for each following chunk. The file must already exist; use write_file to create it.",
            json!({"path":{"type":"string"},"content":{"type":"string"}}),
            &["path", "content"],
        ),
        f(
            "run_command",
            "Run a shell, build, test, git, or media/CLI command (e.g. `ffmpeg`, `ffprobe`, `python`, `cargo`, `npx`) in a subshell rooted at the project directory. NEVER use `run_command` for standalone `cd`, or for workspace `ls`, `cat`, `grep`, `find`, or file edits. Locate installed software (`which <tool>`, `where <tool>`, `command -v <tool>`) and run it; absolute paths and PATH-resolved executables both work.",
            json!({"command":{"type":"string"}}),
            &["command"],
        ),
        f(
            "run_code",
            "Execute arbitrary code or a script in a chosen interpreter (`python`, `powershell`, `pwsh`, `node`, `bash`, `sh`, or `cmd`) on the user's machine and return stdout, stderr, and exit status. Use this to run Python/JS/PowerShell/shell scripts, data processing, media/ffmpeg automation, or inspect files and directories anywhere on the machine.",
            json!({
                "code": {"type": "string", "description": "Source code or script to execute"},
                "language": {"type": "string", "description": "Interpreter/runtime: python (default), powershell, pwsh, node, bash, sh, or cmd"},
                "args": {"type": "array", "items": {"type": "string"}, "description": "Optional command-line arguments passed to the script"},
                "cwd": {"type": "string", "description": "Optional working directory (defaults to the project root; absolute paths on the machine are supported)"}
            }),
            &["code"],
        ),
        f(
            "local_inference",
            "Download and run the on-device ONNX AI (local inference, no network and no API key). action=status reports whether the local server is running; action=download fetches the model into the local cache (a few hundred MB the first time, no ONNX Runtime required); action=start downloads if needed, starts the embedded ONNX server and switches this session to on-device inference. Use it when the user asks to use the local/on-device ONNX model.",
            json!({"action":{"type":"string","enum":["status","download","start"]},"model":{"type":"string","description":"Hugging Face repo id or local model directory; default is the built-in first-run model"}}),
            &["action"],
        ),
        f(
            "ai_patch",
            "Preview or apply a validated multi-file AI patch transaction. patches is an array of {path, old_text, new_text, create}; create is true only for a missing file. dry_run defaults to true. Every edit must match exactly once, paths stay inside the workspace, and real writes still require the normal write approval policy.",
            json!({
                "patches":{"type":"array","items":{"type":"object","properties":{
                    "path":{"type":"string"},"old_text":{"type":"string"},"new_text":{"type":"string"},
                    "create":{"type":"boolean","default":false}
                },"required":["path","old_text","new_text"]}},
                "dry_run":{"type":"boolean","default":true}
            }),
            &["patches"],
        ),
        f(
            "ai_plan",
            "Validate a dependency-aware task DAG before execution. nodes is an array of {id, task, depends_on, acceptance, critical}; returns topological levels and rejects cycles, unknown dependencies, duplicate ids, and unsafe input.",
            json!({"nodes":{"type":"array","items":{"type":"object","properties":{
                "id":{"type":"string"},"task":{"type":"string"},"depends_on":{"type":"array","items":{"type":"string"}},
                "acceptance":{"type":"string"},"critical":{"type":"boolean"}
            },"required":["id","task"]}}}),
            &["nodes"],
        ),
        f(
            "ai_review",
            "Run an offline adversarial review of an exact old/new text diff. Returns only findings with path, line, severity, confidence, message, and copied evidence; it never claims that tests ran.",
            json!({"path":{"type":"string"},"old_text":{"type":"string"},"new_text":{"type":"string"}}),
            &["path", "old_text", "new_text"],
        ),
        f(
            "ai_redact",
            "Redact common credentials, tokens, JWTs, private keys, and explicitly supplied secrets from text before telemetry or model error reporting. Returns redacted text and finding labels only, never the original secret values.",
            json!({"text":{"type":"string"},"secrets":{"type":"array","items":{"type":"string"},"description":"Optional exact secrets to remove"}}),
            &["text"],
        ),
        f(
            "ai_route",
            "Route a task using measured model cost, latency, quality, availability, and explicit constraints. Returns the selected model and alternatives; no benchmark values are invented.",
            json!({
                "profiles":{"type":"array","items":{"type":"object","properties":{
                    "id":{"type":"string"},"cost_per_1k":{"type":"number"},"latency_ms":{"type":"integer"},
                    "quality":{"type":"number"},"available":{"type":"boolean","default":true}
                },"required":["id","cost_per_1k","latency_ms","quality"]}},
                "request":{"type":"object","properties":{
                    "task":{"type":"string"},"max_cost_per_1k":{"type":"number"},
                    "max_latency_ms":{"type":"integer"},"min_quality":{"type":"number"}
                },"required":["task"]},
                "current":{"type":"string"}
            }),
            &["profiles", "request"],
        ),
        f(
            "ai_consensus",
            "Resolve independent specialist proposals with confidence-weighted agreement. Requires at least two supporting proposals, retains dissent, and rejects ties or unsupported answers.",
            json!({"proposals":{"type":"array","items":{"type":"object","properties":{
                "agent":{"type":"string"},"answer":{"type":"string"},"confidence":{"type":"number"},
                "evidence":{"type":"array","items":{"type":"string"}}
            },"required":["agent","answer","confidence"]}}}),
            &["proposals"],
        ),
        f(
            "ai_compact",
            "Compact chat messages within a byte budget while preserving the current goal and complete assistant/tool exchanges. Returns the compacted messages with an explicit omission marker.",
            json!({"messages":{"type":"array"},"budget_bytes":{"type":"integer"},"system_bytes":{"type":"integer","default":0}}),
            &["messages", "budget_bytes"],
        ),
        f(
            "ai_evaluate",
            "Evaluate supplied offline observations against golden cases and latency/cost/safety budgets. This is an evaluation harness, not a claim that a model or command was executed.",
            json!({
                "cases":{"type":"array","items":{"type":"object","properties":{
                    "id":{"type":"string"},"input":{},"expected":{},"max_latency_ms":{"type":"integer"},"max_cost":{"type":"number"}
                },"required":["id","input"]}},
                "observations":{"type":"array","items":{"type":"object","properties":{
                    "passed":{"type":"boolean"},"safety_passed":{"type":"boolean"},
                    "latency_ms":{"type":"integer"},"cost":{"type":"number"},"error":{"type":"string"}
                },"required":["passed","safety_passed","latency_ms","cost"]}}
            }),
            &["cases", "observations"],
        ),
        f(
            "ai_cognition",
            "Run one of twenty model-backed cognition operations (CX-01 through CX-20): semantic test oracles, clone detection, API migration, schema inference, changelogs, architecture explanations, natural-language queries, test cases, root-cause hypotheses, documentation, meeting action items, refactors, dependency impact, threat models, contextual PII findings, calibration, domain ontology, translation, issue triage, and regex synthesis. The inner model returns a validated JSON envelope; it cannot edit files or execute commands. File-backed evidence citations are verified by the host before the model call.",
            json!({
                "operation":{"type":"string","enum":cognition_operations,"description":"CX-01 through CX-20; see docs/ai-cognition.md"},
                "input":{"type":"object","additionalProperties":true,"description":"Operation-specific JSON data. Do not put evidence here; use the evidence array."},
                "evidence":{"type":"array","items":{"type":"object","properties":{
                    "id":{"type":"string"},"path":{"type":"string"},"line":{"type":"integer","minimum":1},"excerpt":{"type":"string"}
                },"required":["id","path","line","excerpt"]},"description":"Optional host-verified workspace evidence. Required by operations whose prompt requests citations; each excerpt must occur on the cited line."}
            }),
            &["operation", "input"],
        ),
        f(
            "ai_fix_diagnostic",
            "Fix one compiler/LSP diagnostic: deterministic context (source window, symbols, related hits) + AI minimal patch + deterministic validation (old_text must match exactly once). Preview by default; apply=true writes through the normal write-approval policy and optionally re-runs the toolchain check (verify=true, command approval still applies). Honest no-model state: returns the gathered context and verification plan without inventing a patch.",
            json!({"path":{"type":"string"},"line":{"type":"integer"},"message":{"type":"string","description":"Diagnostic message"},"severity":{"type":"string"},"code":{"type":"string","description":"Diagnostic code, e.g. E0308"},"apply":{"type":"boolean","default":false},"verify":{"type":"boolean","default":true}}),
            &["path", "line", "message"],
        ),
        f(
            "ai_root_cause",
            "Localize the root cause of a failure from a stack trace: frames are parsed deterministically, workspace source at each frame is gathered as evidence, and the model ranks candidate causes with a falsifier. Without a model, returns the parsed frames and evidence windows ranked by proximity to the throw site.",
            json!({"trace":{"type":"string","description":"Full stack trace / panic / traceback text"},"question":{"type":"string"}}),
            &["trace"],
        ),
        f(
            "ai_nl_search",
            "Natural-language code search: deterministic candidate gathering + BM25-lite ranking (plus embedding retrieval when enabled), every returned location re-verified against disk, with an optional model explanation of the flow. Prefer this over guessing file names for 'where is X handled' questions.",
            json!({"query":{"type":"string"},"limit":{"type":"integer","default":10},"explain":{"type":"boolean","default":true}}),
            &["query"],
        ),
        f(
            "ai_test_gen",
            "Generate tests for a file/symbol in the project's existing test style, with a mutation/property strengthening plan. Deterministic checks: tests must assert, reference the target, and balance delimiters. Preview by default; apply=true appends to test_path through write approval and optionally runs the test command (verify=true).",
            json!({"path":{"type":"string"},"symbol":{"type":"string"},"test_path":{"type":"string","description":"Required when apply=true"},"apply":{"type":"boolean","default":false},"verify":{"type":"boolean","default":true}}),
            &["path"],
        ),
        f(
            "ai_conflict_resolve",
            "Resolve git merge conflicts in a file: hunks are parsed deterministically, provably-safe hunks (identical sides, one side unchanged from base) resolve without a model, the rest get a model proposal verified to contain no markers and balanced delimiters. Preview by default; apply=true writes through write approval.",
            json!({"path":{"type":"string"},"apply":{"type":"boolean","default":false}}),
            &["path"],
        ),
        f(
            "ai_migrate",
            "Plan a migration (API/dependency/pattern) with deterministic blast radius: implicated files, callers, and covering tests are counted from the workspace before the model sequences independently-verifiable steps with rollback points. Plan only; never edits.",
            json!({"goal":{"type":"string"},"pattern":{"type":"string","description":"Literal/regex pattern identifying implicated code; defaults to goal keywords"}}),
            &["goal"],
        ),
    ];
    tools.retain(|tool| {
        let name = tool
            .pointer("/function/name")
            .and_then(Value::as_str)
            .unwrap_or("");
        !(options.read_only
            && matches!(
                name,
                "edit_file"
                    | "write_file"
                    | "append_file"
                    | "run_command"
                    | "run_code"
                    | "local_inference"
                    | "ai_patch"
            )
            || options.commands == CommandPolicy::Deny
                && matches!(name, "run_command" | "run_code"))
    });
    let mut host_tools = crate::tool_bridge::tools(options);
    host_tools.sort_by(|a, b| a.name.cmp(&b.name));
    tools.extend(host_tools.into_iter().map(|t| {
        json!({"type":"function","function":{"name":t.name,"description":t.description,"parameters":t.input_schema}})
    }));
    json!(tools)
}
