//! Socket transport for collaboration (UE-336, round 40).
//!
//! [`super::collab::CollabTransport`] syncs peers through a shared
//! directory — fine for a synced folder, useless for two editors on
//! one machine or a LAN with no shared mount. This module is the
//! socket counterpart: loopback/LAN TCP carrying the same presence
//! and op-log payloads, framed so a stream can be parsed
//! incrementally and corrupt frames are skipped, never fatal.
//!
//! Wire format: each frame is a 4-byte big-endian length followed by
//! that many bytes of one tab-separated UTF-8 line (fields escaped
//! exactly like the directory transport: `\\`, `\t`, `\n`, `\r`).
//! Frame kinds: `hello` (peer id + name, sent on connect), `peer`
//! (presence heartbeat), `op` (one [`TextOp`] for a file at a
//! sequence number), `bye` (clean disconnect). Unknown kinds and
//! malformed payloads are counted and skipped — a peer speaking a
//! newer dialect degrades to the frames both sides understand. A
//! length prefix over [`MAX_FRAME_BYTES`] means the stream is
//! desynchronised beyond recovery: the decoder reports it once and
//! the connection should be dropped (there is no safe resync point
//! in a length-prefixed stream).
//!
//! Honest limits: no authentication, no encryption, no discovery —
//! bind loopback (the default helper) or a trusted LAN only, and
//! treat every frame as untrusted input (ops still go through OT
//! transform + bounds-checked apply on the receiving side). Presence,
//! ops, and comment-thread snapshots (`threads`, round 41) are
//! carried; thread snapshots merge, never replace.

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

use super::collab::{CursorPos, Peer, Selection, TextOp, ThreadStore};

/// Largest accepted frame payload. Presence/op frames are small; an
/// op inserting more than this in one edit belongs in a snapshot,
/// not a live op.
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

/// One collaboration message on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollabFrame {
    Hello { peer_id: String, name: String },
    Presence(Peer),
    Op { file: String, seq: u64, op: TextOp },
    /// Full comment-thread snapshot (`ThreadStore::to_lines`),
    /// merge-applied by the receiver (UE-336 round 41).
    Threads(ThreadStore),
    Bye { peer_id: String },
}

fn escape_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(c),
        }
    }
    out
}

fn unescape_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Encode one frame as length-prefixed wire bytes.
pub fn encode_frame(frame: &CollabFrame) -> Vec<u8> {
    let line = match frame {
        CollabFrame::Hello { peer_id, name } => {
            format!("hello\t{}\t{}", escape_field(peer_id), escape_field(name))
        }
        CollabFrame::Bye { peer_id } => format!("bye\t{}", escape_field(peer_id)),
        CollabFrame::Threads(store) => {
            format!("threads\t{}", escape_field(&store.to_lines()))
        }
        CollabFrame::Presence(peer) => {
            let (has_file, file) = match &peer.file {
                Some(file) => (1, escape_field(file)),
                None => (0, String::new()),
            };
            let (has_selection, anchor, head) = match &peer.selection {
                Some(selection) => (1, selection.anchor, selection.head),
                None => (0, CursorPos::default(), CursorPos::default()),
            };
            format!(
                "peer\t{}\t{}\t{}\t{has_file}\t{file}\t{}\t{}\t{has_selection}\t{}\t{}\t{}\t{}\t{}",
                escape_field(&peer.id),
                escape_field(&peer.name),
                peer.color,
                peer.cursor.line,
                peer.cursor.col,
                anchor.line,
                anchor.col,
                head.line,
                head.col,
                peer.last_seen_ms,
            )
        }
        CollabFrame::Op { file, seq, op } => match op {
            TextOp::Insert { pos, text, author } => format!(
                "op\t{}\t{seq}\t{}\tinsert\t{pos}\t{}",
                escape_field(file),
                escape_field(author),
                escape_field(text)
            ),
            TextOp::Delete { pos, len, author } => format!(
                "op\t{}\t{seq}\t{}\tdelete\t{pos}\t{len}",
                escape_field(file),
                escape_field(author)
            ),
            TextOp::Noop { author } => {
                format!(
                    "op\t{}\t{seq}\t{}\tnoop",
                    escape_field(file),
                    escape_field(author)
                )
            }
        },
    };
    let mut out = Vec::with_capacity(4 + line.len());
    out.extend_from_slice(&(line.len() as u32).to_be_bytes());
    out.extend_from_slice(line.as_bytes());
    out
}

fn decode_payload(line: &str) -> Option<CollabFrame> {
    let fields: Vec<&str> = line.split('\t').collect();
    match fields.first().copied()? {
        "hello" if fields.len() == 3 => {
            let peer_id = unescape_field(fields[1]);
            if peer_id.is_empty() {
                return None;
            }
            Some(CollabFrame::Hello {
                peer_id,
                name: unescape_field(fields[2]),
            })
        }
        "bye" if fields.len() == 2 => Some(CollabFrame::Bye {
            peer_id: unescape_field(fields[1]),
        }),
        "threads" if fields.len() == 2 => {
            ThreadStore::from_lines(&unescape_field(fields[1]))
                .ok()
                .map(CollabFrame::Threads)
        }
        "peer" if fields.len() == 14 => {
            let flag = |field: &str| -> Option<bool> {
                match field {
                    "0" => Some(false),
                    "1" => Some(true),
                    _ => None,
                }
            };
            let id = unescape_field(fields[1]);
            if id.is_empty() {
                return None;
            }
            Some(CollabFrame::Presence(Peer {
                id,
                name: unescape_field(fields[2]),
                color: fields[3].parse().ok()?,
                file: if flag(fields[4])? {
                    Some(unescape_field(fields[5]))
                } else {
                    None
                },
                cursor: CursorPos::new(fields[6].parse().ok()?, fields[7].parse().ok()?),
                selection: if flag(fields[8])? {
                    Some(Selection::new(
                        CursorPos::new(fields[9].parse().ok()?, fields[10].parse().ok()?),
                        CursorPos::new(fields[11].parse().ok()?, fields[12].parse().ok()?),
                    ))
                } else {
                    None
                },
                last_seen_ms: fields[13].parse().ok()?,
            }))
        }
        "op" if fields.len() >= 5 => {
            let file = unescape_field(fields[1]);
            if file.is_empty() {
                return None;
            }
            let seq: u64 = fields[2].parse().ok()?;
            let author = unescape_field(fields[3]);
            let op = match fields[4] {
                "insert" if fields.len() == 7 => {
                    TextOp::insert(fields[5].parse().ok()?, unescape_field(fields[6]), author)
                }
                "delete" if fields.len() == 7 => {
                    TextOp::delete(fields[5].parse().ok()?, fields[6].parse().ok()?, author)
                }
                "noop" if fields.len() == 5 => TextOp::noop(author),
                _ => return None,
            };
            Some(CollabFrame::Op { file, seq, op })
        }
        _ => None,
    }
}

/// Incremental frame decoder: feed arbitrary TCP chunks, get whole
/// frames out. Corrupt payloads (bad UTF-8, unknown kind, malformed
/// fields) are skipped and counted; framing stays synchronised
/// because the length prefix is still honoured.
#[derive(Debug, Default)]
pub struct FrameDecoder {
    buffer: Vec<u8>,
    corrupt_frames: usize,
    desynchronised: bool,
}

impl FrameDecoder {
    pub fn new() -> Self {
        FrameDecoder::default()
    }

    pub fn corrupt_frames(&self) -> usize {
        self.corrupt_frames
    }

    /// True after an over-limit length prefix: drop the connection.
    pub fn is_desynchronised(&self) -> bool {
        self.desynchronised
    }

    pub fn buffered_bytes(&self) -> usize {
        self.buffer.len()
    }

    pub fn push(&mut self, chunk: &[u8]) -> Vec<CollabFrame> {
        let mut frames = Vec::new();
        if self.desynchronised {
            return frames;
        }
        self.buffer.extend_from_slice(chunk);
        loop {
            if self.buffer.len() < 4 {
                break;
            }
            let len = u32::from_be_bytes([
                self.buffer[0],
                self.buffer[1],
                self.buffer[2],
                self.buffer[3],
            ]) as usize;
            if len > MAX_FRAME_BYTES {
                self.desynchronised = true;
                self.corrupt_frames += 1;
                self.buffer.clear();
                break;
            }
            if self.buffer.len() < 4 + len {
                break;
            }
            let payload: Vec<u8> = self.buffer.drain(..4 + len).skip(4).collect();
            match std::str::from_utf8(&payload).ok().and_then(decode_payload) {
                Some(frame) => frames.push(frame),
                None => self.corrupt_frames += 1,
            }
        }
        frames
    }
}

struct PeerConn {
    stream: TcpStream,
    decoder: FrameDecoder,
    addr: SocketAddr,
}

/// Non-blocking socket transport: one optional listener plus any
/// number of peer connections, driven by [`SocketTransport::poll`]
/// from the UI tick (never blocks the frame path). Outbound frames
/// broadcast to every connected peer; dead connections are pruned
/// on poll/send.
pub struct SocketTransport {
    listener: Option<TcpListener>,
    peers: Vec<PeerConn>,
    local_peer_id: String,
    local_name: String,
    last_broadcast_ms: u64,
}

impl SocketTransport {
    pub fn new(peer_id: impl Into<String>, name: impl Into<String>) -> Self {
        SocketTransport {
            listener: None,
            peers: Vec::new(),
            local_peer_id: peer_id.into(),
            local_name: name.into(),
            last_broadcast_ms: 0,
        }
    }

    /// Listen on loopback `port` (0 = ephemeral; read it back with
    /// [`SocketTransport::local_addr`]). Loopback-only by design:
    /// there is no auth on this transport.
    pub fn listen_loopback(&mut self, port: u16) -> io::Result<SocketAddr> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        self.listener = Some(listener);
        Ok(addr)
    }

    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.listener.as_ref().and_then(|l| l.local_addr().ok())
    }

    /// Connect to a listening peer and greet it. The connect itself
    /// is bounded by `timeout`; afterwards the socket is
    /// non-blocking for poll-driven reads.
    pub fn connect(&mut self, addr: SocketAddr, timeout: Duration) -> io::Result<()> {
        let stream = TcpStream::connect_timeout(&addr, timeout)?;
        self.adopt(stream)
    }

    fn adopt(&mut self, stream: TcpStream) -> io::Result<()> {
        stream.set_nonblocking(true)?;
        let _ = stream.set_nodelay(true);
        let addr = stream.peer_addr()?;
        let mut conn = PeerConn {
            stream,
            decoder: FrameDecoder::new(),
            addr,
        };
        let hello = encode_frame(&CollabFrame::Hello {
            peer_id: self.local_peer_id.clone(),
            name: self.local_name.clone(),
        });
        conn.stream.write_all(&hello)?;
        self.peers.push(conn);
        Ok(())
    }

    pub fn peer_count(&self) -> usize {
        self.peers.len()
    }

    /// Broadcast one frame to every peer; returns how many accepted
    /// it. Peers whose socket errors are pruned.
    pub fn broadcast(&mut self, frame: &CollabFrame) -> usize {
        let bytes = encode_frame(frame);
        let mut sent = 0usize;
        self.peers
            .retain_mut(|conn| match conn.stream.write_all(&bytes) {
                Ok(()) => {
                    sent += 1;
                    true
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => true,
                Err(_) => false,
            });
        sent
    }

    /// Accept pending connections and read everything available,
    /// returning `(source_addr, frame)` pairs. Corrupt frames are
    /// skipped inside each connection's decoder; desynchronised or
    /// closed connections are pruned.
    pub fn poll(&mut self) -> Vec<(SocketAddr, CollabFrame)> {
        if let Some(listener) = self.listener.take() {
            let mut accepted = Vec::new();
            loop {
                match listener.accept() {
                    Ok((stream, _)) => accepted.push(stream),
                    Err(_) => break,
                }
            }
            self.listener = Some(listener);
            for stream in accepted {
                let _ = self.adopt(stream);
            }
        }
        let mut out = Vec::new();
        let mut chunk = [0u8; 16 * 1024];
        self.peers.retain_mut(|conn| {
            loop {
                match conn.stream.read(&mut chunk) {
                    Ok(0) => return false, // clean EOF
                    Ok(n) => {
                        for frame in conn.decoder.push(&chunk[..n]) {
                            out.push((conn.addr, frame));
                        }
                        if conn.decoder.is_desynchronised() {
                            return false;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => return true,
                    Err(_) => return false,
                }
            }
        });
        out
    }

    /// True at most once per 2s: heartbeat cadence for presence +
    /// thread broadcasts from the UI tick (never per frame).
    pub fn due_broadcast(&mut self, now_ms: u64) -> bool {
        if now_ms.saturating_sub(self.last_broadcast_ms) >= 2000 {
            self.last_broadcast_ms = now_ms;
            true
        } else {
            false
        }
    }

    /// Say goodbye and drop every connection + the listener.
    pub fn shutdown(&mut self) {
        let _ = self.broadcast(&CollabFrame::Bye {
            peer_id: self.local_peer_id.clone(),
        });
        self.peers.clear();
        self.listener = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_peer() -> Peer {
        let mut peer = Peer::new("alice\t1", "Alice\nAdams", 1234);
        peer.file = Some("src/main.rs".to_string());
        peer.cursor = CursorPos::new(11, 3);
        peer.selection = Some(Selection::new(CursorPos::new(11, 0), CursorPos::new(13, 2)));
        peer
    }

    #[test]
    fn frames_round_trip_through_decoder_splits() {
        let frames = vec![
            CollabFrame::Hello {
                peer_id: "alice".into(),
                name: "Alice".into(),
            },
            CollabFrame::Presence(sample_peer()),
            CollabFrame::Op {
                file: "src/main.rs".into(),
                seq: 42,
                op: TextOp::insert(5, "héllo\tworld\n", "alice"),
            },
            CollabFrame::Op {
                file: "src/main.rs".into(),
                seq: 43,
                op: TextOp::delete(5, 3, "alice"),
            },
            CollabFrame::Bye {
                peer_id: "alice".into(),
            },
        ];
        let wire: Vec<u8> = frames.iter().flat_map(encode_frame).collect();
        // Feed one byte at a time: framing must reassemble exactly.
        let mut decoder = FrameDecoder::new();
        let mut decoded = Vec::new();
        for byte in &wire {
            decoded.extend(decoder.push(&[*byte]));
        }
        assert_eq!(decoded, frames);
        assert_eq!(decoder.corrupt_frames(), 0);
        assert_eq!(decoder.buffered_bytes(), 0);
    }

    #[test]
    fn corrupt_frames_are_skipped_not_fatal() {
        let good = encode_frame(&CollabFrame::Bye {
            peer_id: "bob".into(),
        });
        let mut wire = Vec::new();
        // Unknown kind, malformed op, invalid UTF-8: all skipped.
        for payload in [&b"future\tthing"[..], b"op\t\tNaN", b"\xff\xfe"] {
            wire.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            wire.extend_from_slice(payload);
        }
        wire.extend_from_slice(&good);
        let mut decoder = FrameDecoder::new();
        let frames = decoder.push(&wire);
        assert_eq!(
            frames,
            vec![CollabFrame::Bye {
                peer_id: "bob".into()
            }]
        );
        assert_eq!(decoder.corrupt_frames(), 3);
        assert!(!decoder.is_desynchronised());
        // Over-limit length: desync, reported once, stream dead.
        let mut decoder = FrameDecoder::new();
        let frames = decoder.push(&((MAX_FRAME_BYTES as u32 + 1).to_be_bytes()));
        assert!(frames.is_empty());
        assert!(decoder.is_desynchronised());
        assert!(decoder.push(&good).is_empty());
    }

    #[test]
    fn loopback_peers_exchange_presence_and_ops() {
        let mut host = SocketTransport::new("host", "Host");
        let addr = host.listen_loopback(0).unwrap();
        let mut guest = SocketTransport::new("guest", "Guest");
        guest.connect(addr, Duration::from_secs(5)).unwrap();

        // Guest's hello reaches the host; host greets back on accept.
        let mut host_frames = Vec::new();
        for _ in 0..200 {
            host_frames.extend(host.poll().into_iter().map(|(_, f)| f));
            if !host_frames.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(matches!(
            host_frames.first(),
            Some(CollabFrame::Hello { peer_id, .. }) if peer_id == "guest"
        ));
        assert_eq!(host.peer_count(), 1);

        let op = CollabFrame::Op {
            file: "src/main.rs".into(),
            seq: 1,
            op: TextOp::insert(0, "// hi\n", "guest"),
        };
        assert_eq!(guest.broadcast(&op), 1);
        assert_eq!(guest.broadcast(&CollabFrame::Presence(sample_peer())), 1);
        let mut got = Vec::new();
        for _ in 0..200 {
            got.extend(host.poll().into_iter().map(|(_, f)| f));
            if got.len() >= 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(got.contains(&op), "{got:?}");
        assert!(
            got.iter()
                .any(|f| matches!(f, CollabFrame::Presence(p) if p.id == "alice\t1"))
        );

        guest.shutdown();
        host.shutdown();
    }
    #[test]
    fn threads_frame_round_trips_and_broadcast_cadence() {
        let mut store = ThreadStore::new();
        let id = store.create("src/main.rs", 3, 5, "alice", "look\there", 100);
        store.reply(id, "bob", "on it", 200);
        let wire = encode_frame(&CollabFrame::Threads(store.clone()));
        let mut decoder = FrameDecoder::new();
        assert_eq!(
            decoder.push(&wire),
            vec![CollabFrame::Threads(store)],
            "thread snapshot survives escaping + framing"
        );
        // Corrupt thread payload is skipped, stream stays in sync.
        let bad = b"threads\tnot-a-thread";
        let mut wire = (bad.len() as u32).to_be_bytes().to_vec();
        wire.extend_from_slice(bad);
        wire.extend_from_slice(&encode_frame(&CollabFrame::Bye {
            peer_id: "bob".into(),
        }));
        let frames = decoder.push(&wire);
        assert_eq!(frames.len(), 1);
        assert_eq!(decoder.corrupt_frames(), 1);

        let mut transport = SocketTransport::new("me", "Me");
        assert!(transport.due_broadcast(10_000));
        assert!(!transport.due_broadcast(11_999));
        assert!(transport.due_broadcast(12_000));
    }
}
