use super::*;

#[test]
fn describe_generation_interprets_server_phases() {
    // Idle / older servers without the field.
    let idle = json!({"status": "ok", "generation": null});
    assert!(describe_generation(&idle).contains("no generation active"));
    let legacy = json!({"status": "ok"});
    assert!(describe_generation(&legacy).contains("no generation active"));

    // Prefill: prompt still processing, no token yet.
    let prefill = json!({"status": "ok", "generation": {
        "phase": "prefill", "prompt_tokens": 48210,
        "generated_tokens": 0, "elapsed_s": 42.0, "in_think": false}});
    let text = describe_generation(&prefill);
    assert!(text.contains("prefilling"), "{text}");
    assert!(text.contains("48210"), "{text}");

    // Decode inside a think block: tokens exist but are withheld.
    let think = json!({"status": "ok", "generation": {
        "phase": "decode", "prompt_tokens": 9000,
        "generated_tokens": 640, "elapsed_s": 55.0, "in_think": true}});
    let text = describe_generation(&think);
    assert!(text.contains("<think>"), "{text}");
    assert!(text.contains("640"), "{text}");

    // Plain decode.
    let decode = json!({"status": "ok", "generation": {
        "phase": "decode", "prompt_tokens": 9000,
        "generated_tokens": 120, "elapsed_s": 30.0, "in_think": false}});
    let text = describe_generation(&decode);
    assert!(text.contains("generating (120 tokens"), "{text}");
}

#[test]
fn local_load_failure_recognizes_load_errors() {
    assert!(local_load_failure(
        "local model failed to load: could not list files for Hugging Face model 'onnx-community/SmolLM2-135M-Instruct' (<urlopen error [WinError 10054]>)"
    ));
    assert!(local_load_failure(
        "Local ONNX server failed to load onnx-community/SmolLM2-135M-Instruct: the Hub answered HTTP 404"
    ));
    assert!(local_load_failure(
        "no .onnx file in /tmp/cache/owner--model"
    ));
    assert!(local_load_failure("no tokenizer.json found in /tmp/cache"));
    assert!(local_load_failure(
        "Local ONNX server is not reachable at http://127.0.0.1:8080/v1"
    ));
    // Generic outages are NOT model-load failures.
    assert!(!local_load_failure(
        "Provider request failed. Check the connection"
    ));
    assert!(!local_load_failure(
        "Authentication failed. Check the provider key"
    ));
    assert!(!local_load_failure(
        "The model's output exceeded its size limit"
    ));
}

#[test]
fn length_stop_recovery_retries_once_with_chunking_nudge() {
    // The assembler's exact length-stop report (model_response.rs).
    let msg = "Model stopped with length; partial tool calls were not executed. \
               Adjust the output budget or task.";
    assert!(length_stop_failure(msg, Some(413)));
    // A provider HTTP 413 (request too large) is a different failure.
    assert!(!length_stop_failure("Request Entity Too Large", Some(413)));
    assert!(!length_stop_failure(msg, Some(500)));
    assert!(!length_stop_failure(msg, None));

    // First length stop on a step: retry, with the split-output
    // instruction that makes the retry succeed by chunking.
    let nudge = length_recovery_nudge(0, msg, Some(413)).expect("first stop retries");
    assert!(nudge.contains("append_file"), "{nudge}");
    assert!(nudge.contains("6,000"), "{nudge}");
    // The retry is bounded: a second length stop on the same step
    // gets no further recovery.
    assert!(length_recovery_nudge(1, msg, Some(413)).is_none());
    // Other failures never take the length path.
    assert!(length_recovery_nudge(0, "connection reset", None).is_none());
    assert!(length_recovery_nudge(0, msg, Some(429)).is_none());
}

fn worker(dir: &Path) -> Worker {
    let (_tx, rx) = channel();
    Worker::new(
        dir.to_path_buf(),
        Arc::new(|_| {}),
        rx,
        Arc::new(AtomicBool::new(false)),
    )
}

#[test]
fn remaining_budget_caps_calls_and_parked_approval_expires() {
    let dir =
        std::env::temp_dir().join(format!("termed-builtin-budget-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut w = worker(&dir);
    w.options.task_timeout_secs = 300;
    // No turn deadline recorded: plain task timeout.
    assert_eq!(w.remaining_budget(), Duration::from_secs(300));
    // Mid-turn: only the time left until the deadline, not a fresh
    // task timeout per call.
    w.turn_deadline = Some(Instant::now() + Duration::from_secs(5));
    assert!(w.remaining_budget() <= Duration::from_secs(5));
    assert!(w.call_timeout() <= Duration::from_secs(5));
    // Exhausted budget: approval rejects instead of hanging forever,
    // and the call timeout floors at 1ms rather than zero.
    w.turn_deadline = Some(Instant::now() - Duration::from_secs(1));
    assert_eq!(w.remaining_budget(), Duration::ZERO);
    assert_eq!(w.call_timeout(), Duration::from_millis(1));
    assert!(!w.permission("t1", "run something"));
}

#[test]
fn always_allow_grant_is_inherited_by_later_workers() {
    let dir = std::env::temp_dir().join(format!("termed-builtin-grant-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    // Parent worker whose replies the test controls. The user answers
    // "Always allow" to its first permission request (id 1001).
    let (reply_tx, reply_rx) = channel();
    let mut parent = Worker::new(
        dir.clone(),
        Arc::new(|_| {}),
        reply_rx,
        Arc::new(AtomicBool::new(false)),
    );
    reply_tx
        .send(json!({"id": 1001, "result": {"outcome": {"optionId": "always"}}}))
        .unwrap();
    assert!(parent.permission("t1", "run python code"));
    assert!(parent.always_allow());

    // A worker spawned afterwards into the same delegation tree
    // adopts the shared grant handle (the spawn path does exactly
    // this) and therefore runs a prompt-tier script without asking:
    // no permission request is emitted and the code executes.
    let (child_tx, child_rx) = channel();
    let child_sent: Arc<std::sync::Mutex<Vec<Value>>> =
        Arc::new(std::sync::Mutex::new(Vec::new()));
    let child_sent2 = child_sent.clone();
    let mut child = Worker::new(
        dir.clone(),
        Arc::new(move |v| child_sent2.lock().unwrap().push(v)),
        child_rx,
        Arc::new(AtomicBool::new(false)),
    );
    drop(child_tx);
    child.adopt_always_allow(parent.always_allow_commands.clone());
    let out = child.run_tool(
        "c1",
        "run_code",
        &json!({"code": "import subprocess\nprint(subprocess.run(['echo', 'inherited-ok'], capture_output=True, text=True).stdout.strip())"}),
    );
    assert!(out.contains("inherited-ok"), "{out}");
    let asked =
        child_sent.lock().unwrap().iter().any(|v| {
            v.get("method").and_then(Value::as_str) == Some("session/request_permission")
        });
    assert!(
        !asked,
        "the inherited worker must not re-ask for permission"
    );
}

#[test]
fn run_command_redirects_cd_and_ls_without_spawning_or_prompting() {
    let dir = std::env::temp_dir().join(format!("termed-builtin-shell-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut w = worker(&dir);
    let out = w.run_tool("c1", "run_command", &json!({"command": "cd .."}));
    assert!(out.contains("Redirected to native tool"), "{out}");
    assert!(out.contains("list_files"), "{out}");

    let out = w.run_tool("c2", "run_command", &json!({"command": "ls -la"}));
    assert!(out.contains("Redirected to native tool"), "{out}");
    assert!(out.contains("list_files"), "{out}");

    let out = w.run_tool(
        "c3",
        "run_command",
        &json!({"command": "cd .. && cargo test"}),
    );
    assert!(out.contains("Error:"), "{out}");
    assert!(out.contains("escapes the workspace root"), "{out}");
}

#[test]
fn text_write_tool_does_not_replace_binary_previews() {
    let dir =
        std::env::temp_dir().join(format!("termed-builtin-binary-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut w = worker(&dir);
    for (name, bytes) in [
        ("image.dat", &b"GIF89a\x01\0\x01\0"[..]),
        ("archive.dat", &b"PK\x03\x04\0\0\0\0"[..]),
    ] {
        std::fs::write(dir.join(name), bytes).unwrap();
        let result = w.run_tool(
            "binary",
            "write_file",
            &json!({"path":name,"content":"not pixels"}),
        );
        assert!(result.starts_with("Error: Cannot overwrite"), "{result}");
        assert_eq!(std::fs::read(dir.join(name)).unwrap(), bytes);
    }
}

#[test]
fn chunked_write_then_append_builds_a_file() {
    let dir =
        std::env::temp_dir().join(format!("termed-builtin-append-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut w = worker(&dir);
    let r = w.run_tool(
        "a1",
        "write_file",
        &json!({"path":"big.md","content":"# Title\n\nchunk one\n"}),
    );
    assert!(r.starts_with("Wrote"), "{r}");
    let r = w.run_tool(
        "a2",
        "append_file",
        &json!({"path":"big.md","content":"chunk two\n"}),
    );
    assert!(r.starts_with("Appended"), "{r}");
    let r = w.run_tool(
        "a3",
        "append_file",
        &json!({"path":"big.md","content":"chunk three\n"}),
    );
    assert!(r.starts_with("Appended"), "{r}");
    assert_eq!(
        std::fs::read_to_string(dir.join("big.md")).unwrap(),
        "# Title\n\nchunk one\nchunk two\nchunk three\n"
    );
    // Appending to a file that does not exist points at write_file.
    let r = w.run_tool(
        "a4",
        "append_file",
        &json!({"path":"nope.md","content":"x"}),
    );
    assert!(r.contains("write_file"), "{r}");
    // Appends are governed write orders: sensitive paths block.
    let r = w.run_tool("a5", "append_file", &json!({"path":".env","content":"x"}));
    assert!(r.contains("blocked by policy"), "{r}");
}

#[test]
fn utf16_files_read_edit_and_write_preserve_encoding() {
    let dir = std::env::temp_dir().join(format!("termed-builtin-utf16-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let path = dir.join("src/readme.md");
    std::fs::write(
        &path,
        crate::text_encoding::encode(
            crate::text_encoding::TextEncoding::Utf16Le,
            "hello\nworld\n",
        ),
    )
    .unwrap();
    let mut w = worker(&dir);
    // read_file decodes the UTF-16 BOM file.
    let r = w.run_tool("1", "read_file", &json!({"path":"src/readme.md"}));
    assert!(r.contains("hello") && r.contains("world"), "{r}");
    // edit_file re-encodes to UTF-16 LE with the BOM.
    let r = w.run_tool(
        "2",
        "edit_file",
        &json!({"path":"src/readme.md","old_text":"world","new_text":"there"}),
    );
    assert!(r.starts_with("Edited"), "{r}");
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(b"\xFF\xFE"), "BOM preserved: {bytes:?}");
    let (enc, text) = crate::text_encoding::decode(&bytes).unwrap();
    assert_eq!(enc, crate::text_encoding::TextEncoding::Utf16Le);
    assert_eq!(text, "hello\nthere\n");
    // write_file overwrite preserves the original encoding too.
    let r = w.run_tool(
        "3",
        "write_file",
        &json!({"path":"src/readme.md","content":"new content\n"}),
    );
    assert!(r.starts_with("Wrote"), "{r}");
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(b"\xFF\xFE"));
    let (_, text) = crate::text_encoding::decode(&bytes).unwrap();
    assert_eq!(text, "new content\n");
}

#[test]
fn tools_edit_and_stay_inside_the_project() {
    let dir = std::env::temp_dir().join(format!("termed-builtin-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/a.py"), "x = 1\ny = 2\n").unwrap();
    let mut w = worker(&dir);
    assert!(w.resolve("../../etc/passwd").is_err());
    assert!(w.resolve("src/../src/a.py").is_ok());
    let r = w.run_tool(
        "1",
        "edit_file",
        &json!({"path":"src/a.py","old_text":"y = 2","new_text":"y = 3"}),
    );
    // `/` on every platform, so the model sees one spelling.
    assert_eq!(r, "Edited src/a.py.");
    assert_eq!(
        std::fs::read_to_string(dir.join("src/a.py")).unwrap(),
        "x = 1\ny = 3\n"
    );
    let r = w.run_tool(
        "2",
        "edit_file",
        &json!({"path":"src/a.py","old_text":"nope","new_text":"z"}),
    );
    assert!(r.starts_with("Error: old_text matched 0 times"));
    let r = w.run_tool("3", "search", &json!({"pattern":"y = \\d"}));
    assert_eq!(r, "src/a.py:2: y = 3");
    let r = w.run_tool(
        "4",
        "read_file",
        &json!({"path":"src/a.py","start_line":2,"end_line":2}),
    );
    assert_eq!(r, "y = 3");
    let r = w.run_tool(
        "5",
        "write_file",
        &json!({"path":"new/b.txt","content":"hi\n"}),
    );
    assert!(r.starts_with("Wrote new/b.txt"));
    assert!(
        w.run_tool("6", "list_files", &json!({}))
            .contains("new/b.txt")
    );
}
