use super::*;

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
fn read_only_schemas_and_dispatch_both_restrict_tools() {
    let options = AgentConfig {
        read_only: true,
        sub_agents: false,
        ..Default::default()
    };
    let tools = tools_schema(&options);
    for name in [
        "edit_file",
        "write_file",
        "run_command",
        "run_plugin",
        "local_inference",
        "delegate_task",
    ] {
        assert!(
            !tools
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["function"]["name"] == name)
        );
    }
    let (_tx, rx) = channel();
    let mut worker = Worker::new(
        std::env::temp_dir(),
        Arc::new(|_| {}),
        rx,
        Arc::new(AtomicBool::new(false)),
    );
    worker.options = options;
    for name in [
        "edit_file",
        "write_file",
        "append_file",
        "run_command",
        "run_plugin",
        "local_inference",
    ] {
        assert!(
            worker
                .run_tool("denied", name, &json!({}))
                .contains("read-only")
        );
    }
    worker.options.read_only = false;
    worker.options.commands = CommandPolicy::Deny;
    assert!(
        worker
            .run_tool("denied", "run_command", &json!({"command":"echo never"}))
            .contains("disabled")
    );
}

#[test]
fn full_schema_exposes_local_inference_and_creation_awareness() {
    let options = AgentConfig::default();
    let tools = tools_schema(&options);
    let names: Vec<&str> = tools
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    assert!(names.contains(&"local_inference"));
    assert!(names.contains(&"write_file"));
    assert!(names.contains(&"run_command"));
    let write_file = tools
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["function"]["name"] == "write_file")
        .unwrap();
    let desc = write_file["function"]["description"].as_str().unwrap();
    assert!(desc.contains("whole programs"), "{desc}");
    let run_command = tools
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["function"]["name"] == "run_command")
        .unwrap();
    let desc = run_command["function"]["description"].as_str().unwrap();
    assert!(desc.contains("software"), "{desc}");
    // local_inference is available in read-only-looking schemas only via
    // the non-read-only branch; the read-only branch is checked above.
    assert!(!options.read_only);
}

#[test]
fn local_mode_attaches_referenced_workspace_text_files_and_skips_binaries() {
    let dir = std::env::temp_dir().join(format!(
        "termed-local-snippets-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("ffmpeg.readme.md"),
        "# FFmpeg Audio Guide\nNormalize audio with loudnorm.",
    )
    .unwrap();
    std::fs::write(
        dir.join("track01.lyrics"),
        "Verse 1: Walking through the neon rain",
    )
    .unwrap();
    std::fs::write(dir.join("track01.mp3"), b"\x00\x01\x02binary-mp3").unwrap();

    let mut w = worker(&dir);
    w.options.provider = "local".to_string();
    // Non-loopback endpoint: session/new must not spawn a real server
    // (and download the default model) inside a unit test.
    w.options.local_endpoint = "https://example.invalid/v1".to_string();

    let snippets = w.local_workspace_file_snippets("Please review the ffmpeg.readme.md file");
    let joined = snippets.join("\n\n");
    assert!(
        joined.contains("File contents (`ffmpeg.readme.md`):"),
        "{joined}"
    );
    assert!(
        joined.contains("Normalize audio with loudnorm."),
        "{joined}"
    );
    assert!(!joined.contains("track01.mp3"), "{joined}");

    // Asking only to list files must not dump partial 6-file excerpts that
    // could be mistaken for the complete workspace file list.
    let list_only = w.local_workspace_file_snippets("list the files");
    assert!(list_only.is_empty(), "{list_only:?}");

    // Local inference is the default provider; no remote source is
    // consulted before the on-device model.
    assert!(w.options.uses_local());
    assert!(w.local.is_none());

    let sys = w.system_prompt();
    assert!(sys.contains("<tool_call>"), "{sys}");
    assert!(
        !sys.contains("cannot execute tools, run shell commands, or read files"),
        "{sys}"
    );

    // Restoring history in session/new preserves prior user and assistant turns.
    w.handle(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "session/new",
        "params": {
            "cwd": dir.to_string_lossy(),
            "history": [
                {"role": "user", "content": "list the files"},
                {"role": "assistant", "content": "1. track01.lyrics\n[generation stopped before completion]"}
            ]
        }
    }));
    assert_eq!(w.history.len(), 2);
    assert_eq!(w.history[0]["content"], "list the files");
    assert!(
        w.history[1]["content"]
            .as_str()
            .unwrap()
            .contains("track01.lyrics")
    );

    let _ = std::fs::remove_dir_all(&dir);
}
