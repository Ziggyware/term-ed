//! Loopback socket listener mounting [`A2aServer`] (round 40).
//! Binds 127.0.0.1 only (ephemeral by default), serves the agent card
//! and JSON-RPC task endpoints through the existing handler core, and
//! answers `message/stream` with a real `text/event-stream` body
//! framed from `stream_events_for`. One thread, sequential requests,
//! 2 MiB body cap, read timeout — a local peer surface, not a public
//! server. Shutdown via flag + wake-up connect.
#[allow(unused_imports)]
use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_BODY: usize = 2 * 1024 * 1024;

pub struct A2aListener {
    pub addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    pub server: Arc<Mutex<A2aServer>>,
}

impl A2aListener {
    /// Bind loopback `port` (0 = ephemeral) and start serving.
    pub fn bind(server: A2aServer, port: u16) -> Result<Self, A2aError> {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| A2aError::Transport(format!("A2A bind 127.0.0.1:{port}: {e}")))?;
        let addr = listener
            .local_addr()
            .map_err(|e| A2aError::Transport(e.to_string()))?;
        let server = Arc::new(Mutex::new(server));
        let shutdown = Arc::new(AtomicBool::new(false));
        let (srv, flag) = (server.clone(), shutdown.clone());
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if flag.load(Ordering::SeqCst) {
                    break;
                }
                match stream {
                    Ok(s) => serve_one(s, &srv),
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            addr,
            shutdown,
            handle: Some(handle),
            server,
        })
    }

    /// Point the served agent card at the real bound endpoint
    /// (ephemeral port known only after bind).
    pub fn refresh_card_endpoint(&self, version: &str) {
        if let Ok(mut srv) = self.server.lock() {
            srv.set_card(term_ed_agent_card(&self.endpoint(), version));
        }
    }

    pub fn endpoint(&self) -> String {
        format!("http://{}/a2a", self.addr)
    }

    pub fn shutdown(mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr); // wake accept()
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn serve_one(mut stream: TcpStream, server: &Arc<Mutex<A2aServer>>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let Ok(clone) = stream.try_clone() else { return };
    let mut reader = BufReader::new(clone);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let (Some(method), Some(path)) = (parts.next(), parts.next()) else {
        return;
    };
    let (method, path) = (method.to_string(), path.to_string());
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) if line.trim().is_empty() => break,
            Ok(_) => {
                if let Some((k, v)) = line.split_once(':')
                    && k.trim().eq_ignore_ascii_case("content-length")
                {
                    content_length = v.trim().parse().unwrap_or(0).min(MAX_BODY);
                }
            }
        }
    }
    let mut body = vec![0u8; content_length];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    let body = String::from_utf8_lossy(&body).into_owned();

    // message/stream: run the handler, then frame SSE from task state.
    let is_stream = method.eq_ignore_ascii_case("POST")
        && serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|v| {
                v.get("method")
                    .and_then(Value::as_str)
                    .map(|m| m == "message/stream")
            })
            .unwrap_or(false);
    if is_stream {
        // Incremental: headers first, then each event flushed as
        // framed — the client reducer sees progress live.
        let (events, resp) = {
            let Ok(mut srv) = server.lock() else { return };
            let (_, resp) = srv.handle_http(&method, &path, &body, now_unix());
            let task_id = resp
                .pointer("/result/id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            (srv.stream_events_for(&task_id), resp)
        };
        if !events.is_empty() {
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\
                 Cache-Control: no-cache\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.flush();
            for event in &events {
                let frame = A2aServer::render_sse(std::slice::from_ref(event));
                if stream.write_all(frame.as_bytes()).is_err() {
                    return;
                }
                let _ = stream.flush();
            }
            return;
        }
        // No events (e.g. handler error): answer the JSON-RPC result
        // already computed — never run the handler twice.
        let payload = resp.to_string();
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        );
        let _ = stream.flush();
        return;
    }
    let (status, payload) = {
        let Ok(mut srv) = server.lock() else { return };
        let (status, resp) = srv.handle_http(&method, &path, &body, now_unix());
        (status, resp.to_string())
    };
    let reason = if status == 200 { "OK" } else { "Not Found" };
    let _ = write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};

    fn http(addr: SocketAddr, request: &str) -> String {
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(request.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn loopback_serves_card_and_stream() {
        let card = term_ed_agent_card("http://127.0.0.1/a2a", "0.0.0-test");
        let listener =
            A2aListener::bind(A2aServer::new(card, Box::new(EchoHandler)), 0).unwrap();
        assert!(listener.addr.ip().is_loopback());
        let resp = http(
            listener.addr,
            "GET /.well-known/agent-card.json HTTP/1.1\r\nHost: x\r\n\r\n",
        );
        assert!(resp.contains("200 OK") && resp.contains("term-ed"), "{resp}");
        let body = json!({
            "jsonrpc": "2.0", "id": 1, "method": "message/stream",
            "params": { "message": {
                "kind": "message", "messageId": "m1", "role": "user",
                "parts": [{ "kind": "text", "text": "hello peer" }]
            }}
        })
        .to_string();
        let resp = http(
            listener.addr,
            &format!(
                "POST /a2a HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        assert!(resp.contains("text/event-stream"), "{resp}");
        assert!(resp.contains("data:") && resp.contains("hello peer"), "{resp}");
        listener.shutdown();
    }
    #[test]
    fn incremental_client_streams_from_listener() {
        let card = term_ed_agent_card("http://127.0.0.1/a2a", "0.0.0-test");
        let listener =
            A2aListener::bind(A2aServer::new(card, Box::new(EchoHandler)), 0).unwrap();
        listener.refresh_card_endpoint("0.0.0-test");
        let mut client = A2aClient::new_http(listener.endpoint());
        let mut events = 0usize;
        let task = client
            .submit_streaming_incremental(
                A2aMessage::text("m1", MessageRole::User, "stream me"),
                None,
                1_000,
                &mut |_| events += 1,
            )
            .unwrap();
        assert!(events >= 2, "events={events}");
        assert!(task.is_terminal());
        listener.shutdown();
    }

}
