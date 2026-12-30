mod common;

use serde_json::json;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use termed::agent::{Entry, State};
use termed::app::App;
use termed::config::{AgentConfig, CommandPolicy, Preferences};
use termed::supervision::Status;

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn project(tag: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "termed-supervision-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn provider_shaped_stream_runs_generated_function_child_and_grandchild_with_correct_context() {
    if common::isolate(
        "provider_shaped_stream_runs_generated_function_child_and_grandchild_with_correct_context",
    ) {
        return;
    }
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mock_supervised_gateway.py");
    let mut server = Command::new("python3")
        .arg(fixture)
        .stdout(Stdio::piped())
        .spawn()
        .expect("python fixture starts");
    let mut port = String::new();
    BufReader::new(server.stdout.take().unwrap())
        .read_line(&mut port)
        .unwrap();
    let _server = Server(server);
    let root = project("nested");
    std::fs::write(root.join("notes.txt"), "evidence-marker\n").unwrap();
    std::fs::create_dir_all(root.join(".termed/skills/project")).unwrap();
    std::fs::write(
        root.join(".termed/skills/project/SKILL.md"),
        "# Project\nINHERITED-SKILL-MARKER: cite evidence and distinguish checks actually run.\n",
    )
    .unwrap();
    let mut prefs = Preferences {
        agent: AgentConfig {
            backend: "builtin".into(),
            provider: "custom".into(),
            endpoint: format!("http://127.0.0.1:{}/v1", port.trim()),
            model: "test/provider-contract".into(),
            instructions:
                "ROOT-RULE-MARKER: Preserve the root goal and never claim checks not actually run."
                    .into(),
            skills: vec!["project".into()],
            read_only: true,
            commands: CommandPolicy::Deny,
            plugins: false,
            ..Default::default()
        },
        ..Preferences::default()
    };
    prefs.sub_agents.iter_mut().find(|p|p.id=="coordinator").unwrap().agent.instructions="COORDINATOR-RULE-MARKER: Collect a focused reviewer result, preserve constraints and scope, and verify evidence.".into();
    prefs
        .sub_agents
        .iter_mut()
        .find(|p| p.id == "coordinator")
        .unwrap()
        .agent
        .max_output_tokens = 1024;
    prefs.sub_agents.iter_mut().find(|p|p.id=="reviewer").unwrap().agent.instructions="LEAF-RULE-MARKER: Inspect live notes and cite the exact evidence; do not edit or execute commands.".into();
    prefs.save(&root).unwrap();
    let mut app = App::new(
        root.clone(),
        vec![root.join("notes.txt")],
        "Visual Studio Dark",
        false,
    );
    app.agent.input="ROOT-GOAL-MARKER: Investigate the notes with a coordinator and reviewer; preserve evidence and do not modify files.".into();
    app.agent_send();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut changed_live = false;
    while app.agent.state != State::Ready
        || !app
            .agent
            .entries
            .iter()
            .any(|e| matches!(e,Entry::Agent(s) if s.contains("Nested audit finished")))
    {
        assert!(
            Instant::now() < deadline,
            "nested task stalled: {:?} {:?}",
            app.agent.state,
            app.agent.entries
        );
        app.pump_agent();
        app.pump_plugins();
        if !changed_live&&app.agent.entries.iter().any(|e|matches!(e,Entry::Notice{text,..} if text.contains("Preparing a bounded evidence review"))) {
            app.editor_mut().unwrap().replace_document("evidence-marker\nunsaved-live-marker\n");changed_live=true;
        }
        assert!(
            app.agent.pending_permission().is_none(),
            "read-only tree requested execution"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(changed_live);
    assert_eq!(app.automation.task_count(), 0);
    let records = &app.automation.overwatch.records;
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].depth, 1);
    assert_eq!(records[1].depth, 2);
    assert_eq!(records[1].parent_id, Some(records[0].task_id));
    assert!(
        records
            .iter()
            .all(|r| r.status == Status::Completed && r.result.is_some())
    );
    assert!(app.editor().unwrap().doc.is_dirty());
    assert_eq!(
        std::fs::read_to_string(root.join("notes.txt")).unwrap(),
        "evidence-marker\n"
    );
    assert!(
        app.agent
            .entries
            .iter()
            .any(|e| matches!(e,Entry::Thought(s) if s.contains("Checking task scope")))
    );
}

#[test]
fn cli_exposes_local_onnx_flags_and_no_credential_login() {
    if common::isolate("cli_exposes_local_onnx_flags_and_no_credential_login") {
        return;
    }
    let output = Command::new(env!("CARGO_BIN_EXE_termed"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let help = String::from_utf8_lossy(&output.stdout);
    for flag in [
        "--local",
        "--local-embedding-model",
        "--local-prefetch",
        "--onnx-providers",
        "--onnx-precision",
        "--onnx-threads",
    ] {
        assert!(help.contains(flag), "missing {flag}: {help}");
    }
    assert!(!help.contains("login"), "no credential login flow: {help}");
}

#[test]
fn nested_inheritance_keeps_instructions_skills_provider_and_all_restrictions() {
    if common::isolate("nested_inheritance_keeps_instructions_skills_provider_and_all_restrictions")
    {
        return;
    }
    let mut root = AgentConfig {
        instructions: "ROOT scope".into(),
        skills: vec!["root-skill".into()],
        read_only: true,
        plugins: false,
        commands: CommandPolicy::Deny,
        max_delegations: 3,
        max_steps: 10,
        max_output_tokens: 2048,
        ..Default::default()
    };
    root.use_local();
    let coordinator = AgentConfig {
        instructions: "COORDINATOR role".into(),
        sub_agents: true,
        skills: vec!["coord-skill".into()],
        ..Default::default()
    }
    .restricted_by(&root);
    let leaf = AgentConfig {
        instructions: "LEAF role".into(),
        sub_agents: false,
        ..Default::default()
    }
    .restricted_by(&coordinator);
    assert_eq!(
        leaf.inherited_instructions,
        vec!["ROOT scope", "COORDINATOR role"]
    );
    assert_eq!(leaf.skills, vec!["root-skill", "coord-skill"]);
    assert!(leaf.read_only && leaf.uses_local());
    assert!(!leaf.plugins && !leaf.sub_agents);
    assert_eq!(leaf.commands, CommandPolicy::Deny);
    assert_eq!(leaf.max_steps, 10);
    assert_eq!(leaf.max_delegations, 3);
    assert_eq!(leaf.max_output_tokens, 2048);
    let serialized = serde_json::to_value(&leaf).unwrap();
    assert!(serialized.get("inherited_instructions").is_none());
    assert!(serialized.get("api_key").is_none());
    // An explicit custom child keeps its own endpoint and never inherits a
    // credential variable from the local parent.
    let foreign = AgentConfig {
        provider: "custom".into(),
        endpoint: "https://different.invalid/v1".into(),
        ..Default::default()
    }
    .restricted_by(&root);
    assert!(foreign.uses_custom());
    assert_eq!(foreign.endpoint, "https://different.invalid/v1");
    assert!(foreign.api_key_env.is_empty());
    assert!(
        termed::provider::authorization(&foreign, "https://different.invalid/v1")
            .unwrap()
            .is_none()
    );
    // Removed provider values are rejected, not silently reinterpreted
    // (settings migration rewrites them to local on load instead).
    assert!(
        AgentConfig {
            provider: "removed-provider".into(),
            endpoint: "https://different.invalid/v1".into(),
            ..Default::default()
        }
        .validate()
        .is_err()
    );
    // Custom without an endpoint is invalid.
    assert!(
        AgentConfig {
            provider: "custom".into(),
            ..Default::default()
        }
        .validate()
        .is_err()
    );
    assert_eq!(json!(coordinator.max_agent_depth), 2);
}

#[test]
fn saved_key_file_is_private_and_unreadable_by_file_tools() {
    if common::isolate("saved_key_file_is_private_and_unreadable_by_file_tools") {
        return;
    }
    // A saved key file from an earlier version: local inference never reads
    // it, and file tools cannot open it while it exists.
    let root = project("private-key-file");
    let path = termed::credentials::path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "{\"version\":1,\"saved\":\"test-only\"}").unwrap();
    assert!(termed::credentials::saved_key_exists());
    assert!(termed::credentials::is_private_path(&path));
    assert!(termed::config::workspace_path(&root, &path.to_string_lossy()).is_err());
    assert!(termed::search::TextFile::read(&path).is_none());
    let mut app = App::new(
        root.clone(),
        vec![path.clone()],
        "Visual Studio Dark",
        false,
    );
    assert!(app.editors.is_empty());
    assert!(app.agent.options.uses_local());
    // No credential is ever attached to the local endpoint.
    assert!(
        termed::provider::authorization(&app.agent.options, termed::provider::LOCAL_ENDPOINT)
            .unwrap()
            .is_none()
    );
    #[cfg(unix)]
    {
        let alias = root.join("alias.json");
        std::os::unix::fs::symlink(&path, &alias).unwrap();
        assert!(termed::config::workspace_path(&root, "alias.json").is_err());
        assert!(termed::search::TextFile::read(&alias).is_none());
        app.open_file(&alias);
        assert!(app.editors.is_empty());
        let hard = root.join("hard-alias.json");
        std::fs::hard_link(&path, &hard).unwrap();
        assert!(termed::credentials::is_private_path(&hard));
        assert!(termed::search::TextFile::read(&hard).is_none());
        std::fs::remove_file(hard).unwrap();
        std::fs::remove_file(alias).unwrap();
    }
    termed::credentials::remove_saved().unwrap();
    assert!(!path.exists());
}

#[test]
fn https_bearer_auth_redacts_errors_and_refuses_cross_origin_redirects() {
    if common::isolate("https_bearer_auth_redacts_errors_and_refuses_cross_origin_redirects") {
        return;
    }
    if std::env::var_os("TERMED_SECURITY_CHILD").is_some() {
        let root = PathBuf::from(std::env::var_os("TERMED_SECURITY_ROOT").unwrap());
        let mode = std::env::var("TERMED_SECURITY_MODE").unwrap();
        let captured = root.join(format!("captured-{mode}.json"));
        let leaked = root.join(format!("leaked-{mode}.txt"));
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/mock_provider_security.py");
        let mut server = Command::new("python3")
            .arg(fixture)
            .arg(&mode)
            .arg(root.join("cert.pem"))
            .arg(root.join("key.pem"))
            .arg(&leaked)
            .arg(&captured)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut port = String::new();
        BufReader::new(server.stdout.take().unwrap())
            .read_line(&mut port)
            .unwrap();
        let _server = Server(server);
        let prefs = Preferences {
            agent: AgentConfig {
                backend: "builtin".into(),
                provider: "custom".into(),
                endpoint: format!("https://127.0.0.1:{}/v1", port.trim()),
                api_key_env: "TERMED_TEST_PROVIDER_KEY".into(),
                model: "test/security".into(),
                // Hermetic: https loopback is rejected by ensure_running, so the
                // 403 failover cannot spawn/download a real local ONNX server.
                local_endpoint: "https://127.0.0.1:9/v1".into(),
                ..Default::default()
            },
            ..Preferences::default()
        };
        prefs.save(&root).unwrap();
        let mut app = App::new(root.clone(), vec![], "Visual Studio Dark", false);
        app.agent.input = "Check the local provider contract.".into();
        app.agent_send();
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.agent.state != State::Ready {
            assert!(
                Instant::now() < deadline,
                "security request stalled: {:?}",
                app.agent.entries
            );
            app.pump_agent();
            std::thread::sleep(Duration::from_millis(5));
        }
        let capture: serde_json::Value =
            serde_json::from_slice(&std::fs::read(captured).unwrap_or_else(|e| {
                panic!(
                    "TLS request did not reach provider: {e}; {:?}",
                    app.agent.entries
                )
            }))
            .unwrap();
        assert_eq!(capture["bearer_ok"], true);
        let transcript = format!("{:?}", app.agent.entries);
        assert!(!transcript.contains("test-only-local-provider-secret"));
        if mode == "auth" {
            assert!(transcript.contains("[REDACTED]"));
            assert!(transcript.contains("Authentication failed"));
        }
        assert!(
            !leaked.exists(),
            "A request followed the redirect to another origin"
        );
        return;
    }
    let root = project("https-security");
    let status = Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "1",
            "-subj",
            "/CN=localhost",
            "-addext",
            "subjectAltName=DNS:localhost,IP:127.0.0.1",
            "-addext",
            "basicConstraints=critical,CA:FALSE",
            "-keyout",
        ])
        .arg(root.join("key.pem"))
        .arg("-out")
        .arg(root.join("cert.pem"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("openssl generates local test certificate");
    assert!(status.success());
    for mode in ["auth", "redirect"] {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "https_bearer_auth_redacts_errors_and_refuses_cross_origin_redirects",
            ])
            .env("TERMED_SECURITY_CHILD", "1")
            .env("TERMED_SECURITY_ROOT", &root)
            .env("TERMED_SECURITY_MODE", mode)
            .env("SSL_CERT_FILE", root.join("cert.pem"))
            .env(
                "TERMED_TEST_PROVIDER_KEY",
                "test-only-local-provider-secret",
            )
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "TLS {mode}: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
