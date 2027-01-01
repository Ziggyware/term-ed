use super::*;
#[test]
fn compaction_preserves_current_goal_and_does_not_orphan_tool_results() {
    let mut history = vec![
        json!({"role":"user","content":"old conversation"}),
        json!({"role":"assistant","content":"x".repeat(340*1024)}),
        json!({"role":"user","content":"CURRENT-GOAL"}),
        json!({"role":"assistant","tool_calls":[{"id":"old"}],"content":"x".repeat(340*1024)}),
        json!({"role":"tool","tool_call_id":"old","content":"old evidence"}),
        json!({"role":"assistant","tool_calls":[{"id":"new"}]}),
        json!({"role":"tool","tool_call_id":"new","content":"fresh evidence"}),
    ];
    compact_history(&mut history, 1000, &AgentConfig::default());
    assert_eq!(history.len(), 3);
    assert!(
        history[0]["content"]
            .as_str()
            .unwrap()
            .contains("CURRENT-GOAL")
    );
    assert!(history[0]["content"].as_str().unwrap().contains("omitted"));
    assert_eq!(history[1]["tool_calls"][0]["id"], "new");
    assert_eq!(history[2]["tool_call_id"], "new");
}
/// Serves one SSE response: a line every `gap`, `lines` times.
fn sse_server(gap: Duration, lines: usize) -> String {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = std::io::Read::read(&mut s, &mut buf);
        let _ = s.write_all(
            b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
        );
        for i in 0..lines {
            std::thread::sleep(gap);
            if s.write_all(format!("data: {i}\n\n").as_bytes()).is_err() {
                return;
            }
        }
    });
    format!("http://{addr}/chat/completions")
}
fn read_stream(url: &str, idle: Duration) -> std::io::Result<String> {
    let resp = http()
        .post(url)
        .config()
        .timeout_per_read(Some(idle))
        .timeout_per_call(Some(Duration::from_secs(30)))
        .build()
        .send("{}")
        .map_err(std::io::Error::other)?;
    let mut out = String::new();
    resp.into_body().into_reader().read_to_string(&mut out)?;
    Ok(out)
}
#[test]
fn idle_bound_lets_long_streams_finish_and_cuts_silent_ones() {
    // 6 × 400 ms = 2.4 s total, well past the 1 s idle bound, never idle that long.
    let long = read_stream(
        &sse_server(Duration::from_millis(400), 6),
        Duration::from_secs(1),
    )
    .unwrap();
    assert_eq!(long.matches("data:").count(), 6);
    // A 2.5 s silence before the first byte must trip the same 1 s bound.
    let silent = read_stream(
        &sse_server(Duration::from_millis(2500), 1),
        Duration::from_secs(1),
    );
    assert!(silent.is_err());
}
#[test]
fn provider_errors_redact_the_resolved_key() {
    let key = crate::credentials::secret_from_environment("test-secret-sentinel").unwrap();
    let clean = crate::provider::sanitize(
        "Invalid test-secret-sentinel, echoed test-secret-sentinel",
        Some(&key),
    );
    assert!(!clean.contains("test-secret-sentinel"));
    assert!(clean.contains("[REDACTED]"));
}
