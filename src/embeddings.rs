//! Local ONNX document embeddings and hybrid retrieval.
//!
//! Embeddings answer the question a text search cannot: *"where is the code
//! that deals with this?"* when the words differ. They are computed by the
//! same local server that serves chat (`local_inference/onnx_server.py`), so
//! they need no key, no network and no second process. This is a default
//! path, not an opt-in extra: the server always loads an encoder alongside
//! the chat model.
//!
//! Retrieval is hybrid, because pure vector search misses exact identifiers
//! and pure lexical search misses paraphrases:
//!
//! - dense vectors from the encoder (CLS-pooled BGE by default, query
//!   instruction applied server-side), L2-normalized so cosine is a dot;
//! - BM25 over identifier-aware tokens (camelCase/snake_case split);
//! - reciprocal-rank fusion of the two rankings;
//! - MMR diversification with a per-file cap, so one big file cannot flood
//!   the result list with near-duplicate chunks;
//! - optional cross-encoder reranking when `agent.onnx.rerank_model` is set.
//!
//! The index persists per workspace under the config directory with
//! content-hash invalidation and int8-quantized vectors: unchanged chunks
//! are never re-embedded, and a warm start searches immediately.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering, fence};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::{AgentConfig, RetrievalConfig};

/// Default encoder: BGE small v1.5 (384-dim, CLS pooling, query instruction).
/// ~34 MB quantized; strong code/prose retrieval for its size.
pub const DEFAULT_EMBEDDING_MODEL: &str = "Xenova/bge-small-en-v1.5";
/// Hard cap on indexed chunks; beyond this, chunks are sampled fairly across
/// files (round-robin by position) instead of truncating whole files away.
pub const MAX_INDEX_CHUNKS: usize = 20_000;
const EMBED_BATCH: usize = 64;
const RRF_K: f32 = 60.0;

/// A piece of a file that can be embedded and shown to the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub path: PathBuf,
    pub start_line: usize,
    pub end_line: usize,
    pub text: String,
    /// Content hash (FNV-1a over path + text) for index invalidation.
    pub hash: u64,
}

impl Chunk {
    fn new(path: &Path, start_line: usize, end_line: usize, text: String) -> Self {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for byte in path.to_string_lossy().bytes().chain(text.bytes()) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        Self {
            path: path.to_path_buf(),
            start_line,
            end_line,
            text,
            hash,
        }
    }

    /// Text actually embedded: a path header grounds the vector in where the
    /// code lives, which measurably helps file-level retrieval.
    pub fn embed_text(&self) -> String {
        format!("{}\n{}", self.path.display(), self.text)
    }
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub chunk: Chunk,
    /// Dense cosine similarity (the number shown to the user).
    pub score: f32,
    /// BM25 lexical score (0 when hybrid retrieval is off).
    pub lexical: f32,
}

/// Per-file chunk ceiling: one pathological file must not flood the
/// index build (the index-level fair truncation runs afterwards).
pub const MAX_CHUNKS_PER_FILE: usize = 8192;
/// Total text budget for one workspace collection pass.
pub const MAX_COLLECTED_BYTES: usize = 64 * 1024 * 1024;
/// Persisted-index load ceiling; a larger file is ignored and rebuilt.
pub const MAX_PERSISTED_INDEX_BYTES: u64 = 256 * 1024 * 1024;

/// Split a file into embeddable chunks at line boundaries, preferring to
/// break after a blank line or a closing brace so a chunk is usually one
/// item. Consecutive chunks overlap by `chunk_overlap_lines` so a definition
/// split across a boundary is still retrievable whole.
///
/// Forward progress is guaranteed for every input: a single line longer
/// than `chunk_bytes` (minified/generated code) is split into
/// byte-bounded pieces at char boundaries, and the overlap restart is
/// trimmed from the front until the next piece fits alongside it. The
/// previous implementation rebuilt the overlap including the over-long
/// line and retried the same line forever, doubling the chunk vector
/// until allocation aborted (10 GiB on a real workspace).
pub fn chunk_file_with(path: &Path, text: &str, config: &RetrievalConfig) -> Vec<Chunk> {
    let max_bytes = config.chunk_bytes.max(200);
    // Segments are whole lines, except over-long lines split into
    // max_bytes pieces; every segment therefore fits in an empty chunk.
    let mut segments: Vec<(usize, &str)> = Vec::new();
    for (line_no, line) in text.split('\n').enumerate() {
        if line.len() <= max_bytes {
            segments.push((line_no, line));
        } else {
            let mut rest = line;
            while rest.len() > max_bytes {
                let mut cut = max_bytes;
                while !rest.is_char_boundary(cut) {
                    cut -= 1;
                }
                let (piece, tail) = rest.split_at(cut);
                segments.push((line_no, piece));
                rest = tail;
            }
            if !rest.is_empty() {
                segments.push((line_no, rest));
            }
        }
    }
    let mut out: Vec<Chunk> = Vec::new();
    let mut start = 0usize; // segment index where `current` begins
    let mut current = String::new();
    let mut i = 0usize;
    // Rebuild `current` from the overlap segments before `next`, dropping
    // from the front until `next` fits alongside (or nothing remains).
    fn overlap(
        segments: &[(usize, &str)],
        from: usize,
        next: usize,
        next_len: usize,
        max_bytes: usize,
    ) -> (usize, String) {
        let mut start = from;
        let mut len: usize = segments[start..next]
            .iter()
            .map(|(_, seg)| seg.len() + 1)
            .sum();
        while start < next && len + next_len + 1 > max_bytes {
            len -= segments[start].1.len() + 1;
            start += 1;
        }
        let mut current = String::new();
        for (_, seg) in &segments[start..next] {
            current.push_str(seg);
            current.push('\n');
        }
        (start, current)
    }
    while i < segments.len() && out.len() < MAX_CHUNKS_PER_FILE {
        let (line_no, seg) = segments[i];
        let natural = seg.trim().is_empty() || seg.trim_end().ends_with('}');
        if !current.is_empty() && current.len() + seg.len() + 1 > max_bytes {
            out.push(Chunk::new(
                path,
                segments[start].0,
                segments[i - 1].0,
                std::mem::take(&mut current),
            ));
            let from = i - config.chunk_overlap_lines.min(i - start);
            (start, current) = overlap(&segments, from, i, seg.len(), max_bytes);
            // Fall through and consume segment i: the trimmed overlap
            // plus this segment always fits, so i always advances.
        }
        current.push_str(seg);
        if i + 1 < segments.len() {
            current.push('\n');
        }
        if natural && current.len() > max_bytes / 2 && i + 1 < segments.len() {
            out.push(Chunk::new(path, segments[start].0, line_no, std::mem::take(&mut current)));
            let from = i + 1 - config.chunk_overlap_lines.min(i + 1 - start);
            (start, current) = overlap(
                &segments,
                from,
                i + 1,
                segments[i + 1].1.len(),
                max_bytes,
            );
        }
        i += 1;
    }
    if !current.trim().is_empty() && out.len() < MAX_CHUNKS_PER_FILE {
        out.push(Chunk::new(
            path,
            segments[start].0,
            segments[segments.len() - 1].0,
            current,
        ));
    }
    out.retain(|chunk| !chunk.text.trim().is_empty());
    out
}

pub fn chunk_file(path: &Path, text: &str) -> Vec<Chunk> {
    chunk_file_with(path, text, &RetrievalConfig::default())
}

// --------------------------------------------------------------------------
// Embedding client
// --------------------------------------------------------------------------

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut values = [255u8; 256];
    for (i, byte) in TABLE.iter().enumerate() {
        values[*byte as usize] = i as u8;
    }
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for byte in text.bytes() {
        if byte == b'=' {
            break;
        }
        let value = values[byte as usize];
        if value == 255 {
            continue;
        }
        acc = (acc << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

fn parse_embedding(value: &Value) -> Option<Vec<f32>> {
    if let Some(items) = value.as_array() {
        let vector: Vec<f32> = items
            .iter()
            .filter_map(|v| v.as_f64().map(|f| f as f32))
            .collect();
        return (vector.len() == items.len() && !vector.is_empty()).then_some(vector);
    }
    if let Some(text) = value.as_str() {
        let bytes = base64_decode(text)?;
        if bytes.len() % 4 != 0 || bytes.is_empty() {
            return None;
        }
        return Some(
            bytes
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect(),
        );
    }
    None
}

// --------------------------------------------------------------------------
// Shared-memory IPC + index memory protection
// --------------------------------------------------------------------------
//
// The local server publishes a file-backed shared-memory segment for the
// two request/response shapes that are pure data shuffling: embeddings and
// rerank. Chat stays on HTTP (streaming). Every shared-memory failure —
// discovery, open, timeout, malformed or error response — falls back to
// the HTTP path, so this is strictly an optimization: a server without a
// segment (older build, segment disabled) behaves exactly as before,
// apart from one cached `/healthz` probe per endpoint.
//
// Wire format (must match the Python server exactly): an 8 MiB
// file-backed mapping, a 64-byte little-endian header, then a UTF-8 JSON
// payload using the same body/response shapes as the HTTP endpoints.
//
//   offset  size  field
//   0       u32   magic 0x544D5348
//   4       u32   version (= 1)
//   8       u32   state: 0 idle, 1 request, 2 response, 3 error
//   12      u32   kind: 1 embeddings, 2 rerank
//   16      u64   sequence (client-chosen, echoed by the server)
//   24      u32   payload_len
//   28      u32   capacity (segment length - 64)
//   32      u32   reserved
//   36      ..    padding to 64
//   64      ..    payload JSON
//
// The client writes payload + header fields, fences, and stores
// state=request last; the server answers by writing its payload and
// storing state=response/error with the same sequence. There is no
// cross-process lock in the protocol: one client process is assumed
// (concurrent callers in this process serialize on a mutex), a request
// already in flight is waited out until the timeout, and a stale
// response/error left by a crashed client is simply overwritten.

const SHM_MAGIC: u32 = 0x544D_5348;
const SHM_VERSION: u32 = 1;
const SHM_HEADER_LEN: usize = 64;
const SHM_SEGMENT_LEN: usize = 8 * 1024 * 1024;
const SHM_STATE_IDLE: u32 = 0;
const SHM_STATE_REQUEST: u32 = 1;
const SHM_STATE_RESPONSE: u32 = 2;
const SHM_STATE_ERROR: u32 = 3;
const SHM_KIND_EMBEDDINGS: u32 = 1;
const SHM_KIND_RERANK: u32 = 2;
/// Whole-transaction budget (waiting for idle + waiting for the response)
/// for one embeddings batch or rerank call before falling back to HTTP.
/// Generous next to a warm local encoder, short enough that a wedged
/// segment cannot stall a turn for long before HTTP takes over.
const SHM_TIMEOUT: Duration = Duration::from_secs(5);
const SHM_POLL_INTERVAL: Duration = Duration::from_micros(250);
const SHM_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(2);
/// A negative discovery (no segment advertised) is retried after this
/// long, so a server that starts or restarts with a segment after the
/// first probe is picked up without restarting termed. Positive entries
/// never expire on their own; they are evicted when a transaction fails.
const SHM_NEGATIVE_CACHE_TTL: Duration = Duration::from_secs(30);
/// Cap on index vector bytes `protect_index_memory` will try to lock.
const MAX_PROTECTED_INDEX_BYTES: usize = 512 * 1024 * 1024;

// Header field offsets (see wire-format table above).
const SHM_OFF_MAGIC: usize = 0;
const SHM_OFF_VERSION: usize = 4;
const SHM_OFF_STATE: usize = 8;
const SHM_OFF_KIND: usize = 12;
const SHM_OFF_SEQUENCE: usize = 16;
const SHM_OFF_PAYLOAD_LEN: usize = 24;
const SHM_OFF_CAPACITY: usize = 28;
const SHM_OFF_RESERVED: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ShmHeader {
    magic: u32,
    version: u32,
    state: u32,
    kind: u32,
    sequence: u64,
    payload_len: u32,
    capacity: u32,
    reserved: u32,
}

impl ShmHeader {
    fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < SHM_HEADER_LEN {
            return None;
        }
        let u32_at = |offset: usize| {
            u32::from_le_bytes([
                bytes[offset],
                bytes[offset + 1],
                bytes[offset + 2],
                bytes[offset + 3],
            ])
        };
        let mut sequence = [0u8; 8];
        sequence.copy_from_slice(&bytes[SHM_OFF_SEQUENCE..SHM_OFF_SEQUENCE + 8]);
        Some(Self {
            magic: u32_at(SHM_OFF_MAGIC),
            version: u32_at(SHM_OFF_VERSION),
            state: u32_at(SHM_OFF_STATE),
            kind: u32_at(SHM_OFF_KIND),
            sequence: u64::from_le_bytes(sequence),
            payload_len: u32_at(SHM_OFF_PAYLOAD_LEN),
            capacity: u32_at(SHM_OFF_CAPACITY),
            reserved: u32_at(SHM_OFF_RESERVED),
        })
    }

    /// Inverse of `decode`; the client writes fields in place, so this
    /// exists for tests (fake-server segment setup, round-trip checks).
    #[cfg(test)]
    fn encode(&self) -> [u8; SHM_HEADER_LEN] {
        fn put_u32(bytes: &mut [u8; SHM_HEADER_LEN], offset: usize, value: u32) {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        let mut bytes = [0u8; SHM_HEADER_LEN];
        put_u32(&mut bytes, SHM_OFF_MAGIC, self.magic);
        put_u32(&mut bytes, SHM_OFF_VERSION, self.version);
        put_u32(&mut bytes, SHM_OFF_STATE, self.state);
        put_u32(&mut bytes, SHM_OFF_KIND, self.kind);
        bytes[SHM_OFF_SEQUENCE..SHM_OFF_SEQUENCE + 8].copy_from_slice(&self.sequence.to_le_bytes());
        put_u32(&mut bytes, SHM_OFF_PAYLOAD_LEN, self.payload_len);
        put_u32(&mut bytes, SHM_OFF_CAPACITY, self.capacity);
        put_u32(&mut bytes, SHM_OFF_RESERVED, self.reserved);
        bytes
    }
}

// Direct FFI: no mmap/locking crates are in Cargo.toml, and the surface
// needed here is six calls. Signatures follow POSIX / Win32 exactly.
#[cfg(unix)]
unsafe extern "C" {
    fn mmap(
        addr: *mut std::ffi::c_void,
        len: usize,
        prot: i32,
        flags: i32,
        fd: i32,
        offset: i64,
    ) -> *mut std::ffi::c_void;
    fn munmap(addr: *mut std::ffi::c_void, len: usize) -> i32;
    fn msync(addr: *mut std::ffi::c_void, len: usize, flags: i32) -> i32;
    fn mlock(addr: *const std::ffi::c_void, len: usize) -> i32;
}

#[cfg(windows)]
unsafe extern "system" {
    fn CreateFileMappingW(
        file: *mut std::ffi::c_void,
        attributes: *mut std::ffi::c_void,
        protect: u32,
        max_size_high: u32,
        max_size_low: u32,
        name: *const u16,
    ) -> *mut std::ffi::c_void;
    fn MapViewOfFile(
        mapping: *mut std::ffi::c_void,
        access: u32,
        offset_high: u32,
        offset_low: u32,
        bytes: usize,
    ) -> *mut std::ffi::c_void;
    fn UnmapViewOfFile(base: *const std::ffi::c_void) -> i32;
    fn FlushViewOfFile(base: *const std::ffi::c_void, bytes: usize) -> i32;
    fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    fn VirtualLock(addr: *mut std::ffi::c_void, len: usize) -> i32;
}

/// RAII file-backed shared mapping. Header fields are accessed with
/// volatile byte reads/writes so the compiler can neither cache the state
/// word across polls nor reorder/merge the little-endian encoding.
struct ShmMapping {
    ptr: *mut u8,
    len: usize,
    _file: std::fs::File,
    #[cfg(windows)]
    handle: *mut std::ffi::c_void,
}

impl ShmMapping {
    fn open(path: &Path) -> Result<Self, String> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|e| format!("shared-memory segment {} unreadable: {e}", path.display()))?;
        let file_len = file
            .metadata()
            .map_err(|e| format!("shared-memory segment {} unstatable: {e}", path.display()))?
            .len();
        if file_len <= SHM_HEADER_LEN as u64 {
            return Err(format!(
                "shared-memory segment {} too small ({file_len} bytes)",
                path.display()
            ));
        }
        let len = usize::try_from(file_len.min(SHM_SEGMENT_LEN as u64)).unwrap_or(SHM_SEGMENT_LEN);
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            // PROT_READ | PROT_WRITE, MAP_SHARED: writes are visible to
            // the server process mapping the same file.
            let ptr = unsafe {
                mmap(
                    std::ptr::null_mut(),
                    len,
                    0x1 | 0x2,
                    0x01,
                    file.as_raw_fd(),
                    0,
                )
            };
            if ptr.is_null() || ptr as isize == -1 {
                return Err(format!(
                    "shared-memory segment {} mmap failed: {}",
                    path.display(),
                    std::io::Error::last_os_error()
                ));
            }
            Ok(Self {
                ptr: ptr.cast::<u8>(),
                len,
                _file: file,
            })
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            // PAGE_READWRITE over the existing file; size 0/0 keeps the
            // file's current length. A null name = unnamed mapping backed
            // by the file itself, which is what the server publishes.
            let handle = unsafe {
                CreateFileMappingW(
                    file.as_raw_handle().cast::<std::ffi::c_void>(),
                    std::ptr::null_mut(),
                    0x04,
                    0,
                    0,
                    std::ptr::null(),
                )
            };
            if handle.is_null() {
                return Err(format!(
                    "shared-memory segment {} CreateFileMapping failed: {}",
                    path.display(),
                    std::io::Error::last_os_error()
                ));
            }
            // FILE_MAP_WRITE | FILE_MAP_READ.
            let ptr = unsafe { MapViewOfFile(handle, 0x0002 | 0x0004, 0, 0, len) };
            if ptr.is_null() {
                let error = std::io::Error::last_os_error();
                unsafe { CloseHandle(handle) };
                return Err(format!(
                    "shared-memory segment {} MapViewOfFile failed: {error}",
                    path.display()
                ));
            }
            Ok(Self {
                ptr: ptr.cast::<u8>(),
                len,
                _file: file,
                handle,
            })
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (file, len);
            Err("shared memory is unsupported on this platform".to_string())
        }
    }

    fn read_u32(&self, offset: usize) -> u32 {
        let mut bytes = [0u8; 4];
        for (i, byte) in bytes.iter_mut().enumerate() {
            // SAFETY: offset+4 is within the header, hence within the
            // mapping (open guarantees len > header).
            *byte = unsafe { std::ptr::read_volatile(self.ptr.add(offset + i)) };
        }
        u32::from_le_bytes(bytes)
    }

    fn read_u64(&self, offset: usize) -> u64 {
        let mut bytes = [0u8; 8];
        for (i, byte) in bytes.iter_mut().enumerate() {
            // SAFETY: as read_u32; sequence field ends at offset 24.
            *byte = unsafe { std::ptr::read_volatile(self.ptr.add(offset + i)) };
        }
        u64::from_le_bytes(bytes)
    }

    fn write_u32(&self, offset: usize, value: u32) {
        for (i, byte) in value.to_le_bytes().iter().enumerate() {
            // SAFETY: as read_u32.
            unsafe { std::ptr::write_volatile(self.ptr.add(offset + i), *byte) };
        }
    }

    fn write_u64(&self, offset: usize, value: u64) {
        for (i, byte) in value.to_le_bytes().iter().enumerate() {
            // SAFETY: as read_u64.
            unsafe { std::ptr::write_volatile(self.ptr.add(offset + i), *byte) };
        }
    }

    fn header(&self) -> ShmHeader {
        let mut bytes = [0u8; SHM_HEADER_LEN];
        for (i, byte) in bytes.iter_mut().enumerate() {
            // SAFETY: header fits in the mapping (open guarantees
            // len > header).
            *byte = unsafe { std::ptr::read_volatile(self.ptr.add(i)) };
        }
        ShmHeader::decode(&bytes).expect("64-byte header always decodes")
    }

    fn write_payload(&self, payload: &[u8]) {
        debug_assert!(payload.len() <= self.len - SHM_HEADER_LEN);
        // SAFETY: caller bounded payload by capacity <= len - header;
        // source and mapping do not overlap.
        unsafe {
            std::ptr::copy_nonoverlapping(
                payload.as_ptr(),
                self.ptr.add(SHM_HEADER_LEN),
                payload.len(),
            );
        }
    }

    fn read_payload(&self, len: usize) -> Vec<u8> {
        debug_assert!(len <= self.len - SHM_HEADER_LEN);
        let mut out = vec![0u8; len];
        // SAFETY: caller bounded len by capacity; destination is fresh.
        unsafe {
            std::ptr::copy_nonoverlapping(self.ptr.add(SHM_HEADER_LEN), out.as_mut_ptr(), len);
        }
        out
    }

    /// Best-effort flush toward the backing file. Coherence between
    /// processes mapping the same file does not depend on this; it only
    /// nudges writeback, so failure is ignored.
    fn flush(&self) {
        #[cfg(unix)]
        unsafe {
            // MS_ASYNC (= 1 on Linux and Darwin).
            msync(self.ptr.cast::<std::ffi::c_void>(), self.len, 1);
        }
        #[cfg(windows)]
        unsafe {
            FlushViewOfFile(self.ptr.cast::<std::ffi::c_void>(), self.len);
        }
    }
}

impl Drop for ShmMapping {
    fn drop(&mut self) {
        #[cfg(unix)]
        unsafe {
            munmap(self.ptr.cast::<std::ffi::c_void>(), self.len);
        }
        #[cfg(windows)]
        unsafe {
            UnmapViewOfFile(self.ptr.cast::<std::ffi::c_void>());
            CloseHandle(self.handle);
        }
    }
}

/// Why a shared-memory transaction failed. `evict` tells discovery to
/// drop the cached segment path so the next call re-probes `/healthz`
/// (server may have restarted onto a new segment); an oversize payload
/// says nothing about the segment's health, so it does not evict.
struct ShmFailure {
    /// Retained for tests/diagnostics; production fallback is silent,
    /// matching the HTTP path's failure handling.
    #[allow(dead_code)]
    message: String,
    evict: bool,
}

impl ShmFailure {
    fn new(message: String) -> Self {
        Self {
            message,
            evict: true,
        }
    }
}

static SHM_SEQUENCE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Unique-enough request sequence: wall-clock nanos mixed with pid and a
/// per-process counter, so a stale response from an earlier client (or an
/// earlier request of ours) never matches by accident.
fn next_shm_sequence() -> u64 {
    let counter = SHM_SEQUENCE_COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let sequence =
        nanos ^ (u64::from(std::process::id()) << 32) ^ counter.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    if sequence == 0 { 1 } else { sequence }
}

/// One shared-memory transaction. Concurrent callers in this process
/// serialize on a static mutex; `timeout` bounds the whole exchange
/// (waiting for idle plus waiting for the response).
fn shm_request(
    path: &Path,
    kind: u32,
    body: &Value,
    timeout: Duration,
) -> Result<Value, ShmFailure> {
    static TRANSACTION: Mutex<()> = Mutex::new(());
    let _guard = TRANSACTION.lock().unwrap_or_else(|e| e.into_inner());
    shm_request_locked(path, kind, body, timeout)
}

fn shm_request_locked(
    path: &Path,
    kind: u32,
    body: &Value,
    timeout: Duration,
) -> Result<Value, ShmFailure> {
    let payload = serde_json::to_vec(body)
        .map_err(|e| ShmFailure::new(format!("shared-memory request unserializable: {e}")))?;
    let deadline = Instant::now() + timeout;
    let mapping = ShmMapping::open(path).map_err(ShmFailure::new)?;
    let header = mapping.header();
    if header.magic != SHM_MAGIC || header.version != SHM_VERSION {
        return Err(ShmFailure::new(format!(
            "shared-memory segment {} has magic {:#010x} version {}, expected {SHM_MAGIC:#010x} v{SHM_VERSION}",
            path.display(),
            header.magic,
            header.version
        )));
    }
    let capacity = (header.capacity as usize).min(mapping.len - SHM_HEADER_LEN);
    if capacity == 0 {
        return Err(ShmFailure::new(format!(
            "shared-memory segment {} advertises zero capacity",
            path.display()
        )));
    }
    if payload.len() > capacity {
        return Err(ShmFailure {
            message: format!(
                "shared-memory payload of {} bytes exceeds segment capacity {capacity}",
                payload.len()
            ),
            evict: false,
        });
    }
    // Wait out a request already in flight. Idle, or a stale
    // response/error nobody collected, can be overwritten immediately.
    loop {
        match mapping.read_u32(SHM_OFF_STATE) {
            SHM_STATE_IDLE | SHM_STATE_RESPONSE | SHM_STATE_ERROR => break,
            SHM_STATE_REQUEST => {
                if Instant::now() >= deadline {
                    return Err(ShmFailure::new(
                        "shared-memory segment stayed busy until timeout".to_string(),
                    ));
                }
                std::thread::sleep(SHM_POLL_INTERVAL);
            }
            other => {
                return Err(ShmFailure::new(format!(
                    "shared-memory segment {} has unknown state {other}",
                    path.display()
                )));
            }
        }
    }
    let sequence = next_shm_sequence();
    mapping.write_payload(&payload);
    mapping.write_u32(SHM_OFF_KIND, kind);
    mapping.write_u64(SHM_OFF_SEQUENCE, sequence);
    mapping.write_u32(SHM_OFF_PAYLOAD_LEN, payload.len() as u32);
    // Payload and header must be visible before the state store that
    // hands the segment to the server.
    fence(Ordering::SeqCst);
    mapping.write_u32(SHM_OFF_STATE, SHM_STATE_REQUEST);
    fence(Ordering::SeqCst);
    mapping.flush();
    loop {
        let state = mapping.read_u32(SHM_OFF_STATE);
        if (state == SHM_STATE_RESPONSE || state == SHM_STATE_ERROR)
            && mapping.read_u64(SHM_OFF_SEQUENCE) == sequence
        {
            fence(Ordering::SeqCst);
            let payload_len = mapping.read_u32(SHM_OFF_PAYLOAD_LEN) as usize;
            if payload_len > capacity {
                mapping.write_u32(SHM_OFF_STATE, SHM_STATE_IDLE);
                return Err(ShmFailure::new(format!(
                    "shared-memory response payload_len {payload_len} exceeds capacity {capacity}"
                )));
            }
            let bytes = mapping.read_payload(payload_len);
            // Free the segment before parsing; the payload is copied out.
            mapping.write_u32(SHM_OFF_STATE, SHM_STATE_IDLE);
            fence(Ordering::SeqCst);
            mapping.flush();
            if state == SHM_STATE_ERROR {
                let detail = serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
                    .unwrap_or_else(|| String::from_utf8_lossy(&bytes).chars().take(200).collect());
                return Err(ShmFailure::new(format!(
                    "shared-memory server error: {detail}"
                )));
            }
            return serde_json::from_slice::<Value>(&bytes).map_err(|e| {
                ShmFailure::new(format!("shared-memory response malformed JSON: {e}"))
            });
        }
        // Still in flight, or a response/error carrying someone else's
        // (stale) sequence: keep waiting until the deadline, then fall
        // back. The segment is left untouched on timeout — an in-flight
        // request completes into a stale response the next caller
        // overwrites.
        if Instant::now() >= deadline {
            return Err(ShmFailure::new(
                "shared-memory request timed out waiting for response".to_string(),
            ));
        }
        std::thread::sleep(SHM_POLL_INTERVAL);
    }
}

/// Segment path advertised by a `/healthz` body, if any.
fn parse_shm_segment(health: &Value) -> Option<PathBuf> {
    health
        .get("shm_segment")?
        .as_str()
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

/// Only a loopback server can share memory with us; never probe (or trust
/// a segment path from) a remote endpoint.
fn is_loopback_endpoint(endpoint: &str) -> bool {
    let Some(rest) = endpoint.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        stripped.split(']').next().unwrap_or("")
    } else {
        authority
            .rsplit_once(':')
            .map(|(host, _)| host)
            .unwrap_or(authority)
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

struct ShmDiscovery {
    segment: Option<PathBuf>,
    discovered_at: Instant,
}

fn shm_discovery_cache() -> &'static Mutex<HashMap<String, ShmDiscovery>> {
    static CACHE: OnceLock<Mutex<HashMap<String, ShmDiscovery>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Cached `/healthz` discovery of the server's segment for `endpoint`.
/// Negative results expire after `SHM_NEGATIVE_CACHE_TTL`; positive ones
/// are evicted by `try_shm_request` when a transaction fails.
fn discover_shm_segment(http: &ureq::Agent, endpoint: &str) -> Option<PathBuf> {
    if !is_loopback_endpoint(endpoint) {
        return None;
    }
    let key = endpoint.trim_end_matches('/').to_string();
    {
        let cache = shm_discovery_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = cache.get(&key)
            && (entry.segment.is_some() || entry.discovered_at.elapsed() < SHM_NEGATIVE_CACHE_TTL)
        {
            return entry.segment.clone();
        }
    }
    let segment = (|| {
        use std::io::Read;
        let response = http
            .get(format!("{key}/healthz"))
            .config()
            .timeout_per_call(Some(SHM_DISCOVERY_TIMEOUT))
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
        let health: Value = serde_json::from_str(&text).ok()?;
        parse_shm_segment(&health)
    })();
    shm_discovery_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(
            key,
            ShmDiscovery {
                segment: segment.clone(),
                discovered_at: Instant::now(),
            },
        );
    segment
}

/// Best-effort shared-memory request: `Some(payload)` on success, `None`
/// on any failure (caller falls back to HTTP). A failed transaction
/// evicts the cached segment so the next call re-discovers.
fn try_shm_request(http: &ureq::Agent, endpoint: &str, kind: u32, body: &Value) -> Option<Value> {
    let segment = discover_shm_segment(http, endpoint)?;
    match shm_request(&segment, kind, body, SHM_TIMEOUT) {
        Ok(payload) => Some(payload),
        Err(failure) => {
            if failure.evict {
                let key = endpoint.trim_end_matches('/');
                let mut cache = shm_discovery_cache()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if cache
                    .get(key)
                    .is_some_and(|entry| entry.segment.as_deref() == Some(segment.as_path()))
                {
                    cache.remove(key);
                }
            }
            None
        }
    }
}

fn should_lock_index_bytes(total: usize) -> bool {
    total > 0 && total <= MAX_PROTECTED_INDEX_BYTES
}

fn lock_memory(ptr: *const u8, len: usize) -> bool {
    if ptr.is_null() || len == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: ptr/len describe a live allocation owned by the caller;
        // mlock only pins its pages and reports failure via -1.
        unsafe { mlock(ptr.cast::<std::ffi::c_void>(), len) == 0 }
    }
    #[cfg(windows)]
    {
        // SAFETY: as above; VirtualLock returns nonzero on success.
        unsafe { VirtualLock(ptr.cast_mut().cast::<std::ffi::c_void>(), len) != 0 }
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

/// Best-effort pin of the index's vector storage in RAM (mlock /
/// VirtualLock) so dense search does not page-fault its way through a
/// cold index. Returns true only when every non-empty vector buffer was
/// locked; partial success still locks what it could and returns false.
///
/// One-way by design: there is no unlock counterpart, and freed heap
/// pages can stay locked until process exit, so call this once on a
/// long-lived index — not on every rebuild. Failure is normal (memlock
/// rlimit, working-set quota) and must never block retrieval. Vector
/// buffers are per-chunk allocations, so page rounding makes the locked
/// footprint larger than the vector bytes; the 512 MiB cap is on vector
/// bytes. Not called anywhere yet; the coordinator wires it.
pub fn protect_index_memory(index: &Index) -> bool {
    let total: usize = index
        .vectors
        .iter()
        .map(|vector| vector.len() * std::mem::size_of::<f32>())
        .sum();
    if !should_lock_index_bytes(total) {
        return false;
    }
    let mut any = false;
    let mut all = true;
    for vector in &index.vectors {
        if vector.is_empty() {
            continue;
        }
        any = true;
        if !lock_memory(
            vector.as_ptr().cast::<u8>(),
            vector.len() * std::mem::size_of::<f32>(),
        ) {
            all = false;
        }
    }
    any && all
}

/// Parse an embeddings response body (shared by the HTTP and
/// shared-memory transports, which return identical shapes).
fn parse_embeddings_payload(payload: &Value) -> Result<Vec<Vec<f32>>, String> {
    let data = payload
        .get("data")
        .and_then(Value::as_array)
        .ok_or("embedding response has no data array")?;
    let mut indexed: Vec<(usize, Vec<f32>)> = Vec::new();
    for item in data {
        let index = item.get("index").and_then(Value::as_u64).unwrap_or(0);
        let vector = item
            .get("embedding")
            .and_then(parse_embedding)
            .ok_or("embedding response has a malformed vector")?;
        indexed.push((index as usize, vector));
    }
    indexed.sort_by_key(|(index, _)| *index);
    Ok(indexed.into_iter().map(|(_, v)| v).collect())
}

/// Parse a rerank response body into a hit order (shared by both
/// transports). `None` on any shape mismatch; caller keeps fused order.
fn parse_rerank_order(payload: &Value, hits_len: usize) -> Option<Vec<usize>> {
    let results = payload.get("results").and_then(Value::as_array)?;
    let mut order: Vec<usize> = results
        .iter()
        .filter_map(|item| item.get("index").and_then(Value::as_u64))
        .map(|index| index as usize)
        .filter(|index| *index < hits_len)
        .collect();
    if order.len() != hits_len {
        return None;
    }
    order.dedup();
    if order.len() != hits_len {
        return None;
    }
    Some(order)
}

/// Embed texts with the local server. `kind` is "query" or "passage" so the
/// server can apply the model's asymmetric instruction prefixes. Vectors
/// come back L2-normalized (renormalized here defensively).
pub fn embed_texts(
    http: &ureq::Agent,
    endpoint: &str,
    model: &str,
    texts: &[String],
    kind: &str,
) -> Result<Vec<Vec<f32>>, String> {
    embed_texts_bounded(http, endpoint, model, texts, kind, None, None)
}

/// [`embed_texts`] with a per-batch call timeout and an overall deadline,
/// so a cold or foreign embedding server cannot stall an agent turn:
/// each batch gets at most `per_call`, and no batch starts after
/// `deadline`. `None` bounds keep the caller's HTTP agent timeouts.
pub fn embed_texts_bounded(
    http: &ureq::Agent,
    endpoint: &str,
    model: &str,
    texts: &[String],
    kind: &str,
    deadline: Option<Instant>,
    per_call: Option<Duration>,
) -> Result<Vec<Vec<f32>>, String> {
    let mut out: Vec<Vec<f32>> = Vec::with_capacity(texts.len());
    for batch in texts.chunks(EMBED_BATCH) {
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err("embedding deadline exceeded".into());
        }
        let url = format!("{}/embeddings", endpoint.trim_end_matches('/'));
        // Prefer compact base64 float32; fall back to plain JSON floats for
        // servers that do not speak the extensions.
        let attempts = [
            json!({"model": model, "input": batch, "input_type": kind,
                   "encoding_format": "base64"}),
            json!({"model": model, "input": batch}),
        ];
        let mut last_error = String::new();
        let mut batch_vectors: Option<Vec<Vec<f32>>> = None;
        // Shared memory first, with the same body as the first HTTP
        // attempt; any failure (including a malformed or short response)
        // falls through to HTTP below.
        if let Some(payload) = try_shm_request(http, endpoint, SHM_KIND_EMBEDDINGS, &attempts[0])
            && let Ok(vectors) = parse_embeddings_payload(&payload)
            && vectors.len() == batch.len()
        {
            batch_vectors = Some(vectors);
        }
        for (attempt, body) in attempts.iter().enumerate() {
            if batch_vectors.is_some() {
                break;
            }
            let call_timeout = match (per_call, deadline) {
                (Some(per_call), Some(deadline)) => {
                    Some(per_call.min(deadline.saturating_duration_since(Instant::now())))
                }
                (Some(per_call), None) => Some(per_call),
                (None, Some(deadline)) => {
                    Some(deadline.saturating_duration_since(Instant::now()))
                }
                (None, None) => None,
            };
            let request = http
                .post(&url)
                .config()
                .timeout_per_call(call_timeout)
                .build();
            match request.send_json(body) {
                Ok(mut response) => {
                    let payload: Value = response
                        .body_mut()
                        .read_json()
                        .map_err(|e| format!("embedding response unreadable: {e}"))?;
                    batch_vectors = Some(parse_embeddings_payload(&payload)?);
                    break;
                }
                Err(ureq::Error::StatusCode(400)) if attempt == 0 => {
                    last_error = "server rejected extended embedding options".into();
                    continue;
                }
                Err(e) => {
                    return Err(format!(
                        "local ONNX embeddings unavailable at {endpoint} ({e}). \
                         termed manages the embedded server itself; details are in \
                         the server log at {}",
                        crate::local_server::log_path().display()
                    ));
                }
            }
        }
        let vectors = batch_vectors.ok_or(last_error)?;
        if vectors.len() != batch.len() {
            return Err(format!(
                "embedding server returned {} vectors for {} inputs",
                vectors.len(),
                batch.len()
            ));
        }
        for mut vector in vectors {
            let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
            if norm > 0.0 {
                for value in &mut vector {
                    *value /= norm;
                }
            }
            out.push(vector);
        }
    }
    Ok(out)
}

// --------------------------------------------------------------------------
// BM25 lexical index
// --------------------------------------------------------------------------

/// Identifier-aware tokenizer: splits on non-alphanumerics, snake_case and
/// camelCase, lowercases, drops one-character noise.
pub fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut prev_lower = false;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && prev_lower && current.len() >= 2 {
                tokens.push(std::mem::take(&mut current));
            }
            prev_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
            current.push(ch.to_ascii_lowercase());
        } else {
            if current.len() >= 2 {
                tokens.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
            prev_lower = false;
        }
    }
    if current.len() >= 2 {
        tokens.push(current);
    }
    tokens
}

struct Bm25 {
    doc_freq: HashMap<String, usize>,
    doc_len: Vec<usize>,
    avg_len: f32,
    term_freq: Vec<HashMap<String, usize>>,
}

impl Bm25 {
    fn build(chunks: &[Chunk]) -> Self {
        let mut doc_freq: HashMap<String, usize> = HashMap::new();
        let mut term_freq = Vec::with_capacity(chunks.len());
        let mut doc_len = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            let tokens = tokenize(&chunk.embed_text());
            let mut freq: HashMap<String, usize> = HashMap::new();
            for token in &tokens {
                *freq.entry(token.clone()).or_insert(0) += 1;
            }
            for token in freq.keys() {
                *doc_freq.entry(token.clone()).or_insert(0) += 1;
            }
            doc_len.push(tokens.len());
            term_freq.push(freq);
        }
        let avg_len = if doc_len.is_empty() {
            1.0
        } else {
            doc_len.iter().sum::<usize>() as f32 / doc_len.len() as f32
        };
        Self {
            doc_freq,
            doc_len,
            avg_len: avg_len.max(1.0),
            term_freq,
        }
    }

    fn score(&self, query_tokens: &[String], doc: usize) -> f32 {
        const K1: f32 = 1.2;
        const B: f32 = 0.75;
        let n = self.doc_len.len() as f32;
        let mut score = 0.0f32;
        for token in query_tokens {
            let Some(&freq) = self.term_freq[doc].get(token) else {
                continue;
            };
            let df = *self.doc_freq.get(token).unwrap_or(&0) as f32;
            let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
            let freq = freq as f32;
            let norm = 1.0 - B + B * (self.doc_len[doc] as f32 / self.avg_len);
            score += idf * (freq * (K1 + 1.0)) / (freq + K1 * norm);
        }
        score
    }
}

// --------------------------------------------------------------------------
// Persistent index
// --------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct PersistedEntry {
    path: String,
    start_line: usize,
    end_line: usize,
    hash: u64,
    text: String,
    /// int8-quantized normalized vector (value / 127).
    vector: Vec<i8>,
}

#[derive(Serialize, Deserialize)]
struct PersistedIndex {
    version: u32,
    model: String,
    workspace: String,
    entries: Vec<PersistedEntry>,
}

fn index_path(workspace: &Path) -> PathBuf {
    let canonical = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in canonical.to_string_lossy().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    crate::config::config_dir()
        .join("index")
        .join(format!("{hash:016x}.json"))
}

fn quantize(vector: &[f32]) -> Vec<i8> {
    vector
        .iter()
        .map(|v| (v * 127.0).round().clamp(-127.0, 127.0) as i8)
        .collect()
}

fn dequantize(vector: &[i8]) -> Vec<f32> {
    let mut out: Vec<f32> = vector.iter().map(|v| f32::from(*v) / 127.0).collect();
    let norm = out.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 {
        for value in &mut out {
            *value /= norm;
        }
    }
    out
}

/// Fair truncation: round-robin by chunk position within each file, so a
/// huge tree keeps coverage of every file instead of the first files whole.
fn fair_truncate(chunks: Vec<Chunk>, cap: usize) -> Vec<Chunk> {
    if chunks.len() <= cap {
        return chunks;
    }
    let mut by_file: HashMap<PathBuf, Vec<Chunk>> = HashMap::new();
    let mut order: Vec<PathBuf> = Vec::new();
    for chunk in chunks {
        if !by_file.contains_key(&chunk.path) {
            order.push(chunk.path.clone());
        }
        by_file.entry(chunk.path.clone()).or_default().push(chunk);
    }
    let mut out = Vec::with_capacity(cap);
    let mut round = 0usize;
    while out.len() < cap {
        let mut progressed = false;
        for path in &order {
            if out.len() >= cap {
                break;
            }
            if let Some(chunk) = by_file[path].get(round) {
                out.push(chunk.clone());
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
        round += 1;
    }
    out
}

pub struct Index {
    chunks: Vec<Chunk>,
    vectors: Vec<Vec<f32>>,
    bm25: Bm25,
    config: RetrievalConfig,
}

impl Index {
    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// Hybrid search: dense cosine + BM25 fused by reciprocal rank, then
    /// MMR diversification with a per-file cap.
    pub fn search(&self, query_vector: &[f32], query_text: &str, limit: usize) -> Vec<Hit> {
        if self.chunks.is_empty() || limit == 0 {
            return Vec::new();
        }
        let query_tokens = tokenize(query_text);
        let dense: Vec<f32> = self
            .vectors
            .iter()
            .map(|vector| {
                vector
                    .iter()
                    .zip(query_vector)
                    .map(|(a, b)| a * b)
                    .sum::<f32>()
            })
            .collect();
        let lexical: Vec<f32> = if self.config.hybrid {
            (0..self.chunks.len())
                .map(|doc| self.bm25.score(&query_tokens, doc))
                .collect()
        } else {
            vec![0.0; self.chunks.len()]
        };
        // Ranks for reciprocal-rank fusion.
        let rank_of = |scores: &[f32]| -> Vec<usize> {
            let mut order: Vec<usize> = (0..scores.len()).collect();
            order.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]));
            let mut ranks = vec![0usize; scores.len()];
            for (rank, index) in order.into_iter().enumerate() {
                ranks[index] = rank;
            }
            ranks
        };
        let dense_ranks = rank_of(&dense);
        let lexical_ranks = rank_of(&lexical);
        let fused: Vec<f32> = (0..self.chunks.len())
            .map(|i| {
                let mut score = 1.0 / (RRF_K + dense_ranks[i] as f32);
                if self.config.hybrid && lexical[i] > 0.0 {
                    score += 1.0 / (RRF_K + lexical_ranks[i] as f32);
                }
                score
            })
            .collect();
        // Candidates: dense-similar, or lexically exact when hybrid.
        let mut candidates: Vec<usize> = (0..self.chunks.len())
            .filter(|&i| {
                dense[i] >= self.config.min_score || (self.config.hybrid && lexical[i] > 0.0)
            })
            .collect();
        candidates.sort_by(|a, b| fused[*b].total_cmp(&fused[*a]));
        candidates.truncate(limit.saturating_mul(8).max(limit));
        // MMR: relevance (fused, normalized) minus redundancy vs selected.
        let max_fused = candidates
            .first()
            .map(|&i| fused[i])
            .unwrap_or(1.0)
            .max(f32::EPSILON);
        let lambda = self.config.mmr_lambda.clamp(0.0, 1.0);
        let mut selected: Vec<usize> = Vec::new();
        let mut per_file: HashMap<&Path, usize> = HashMap::new();
        while selected.len() < limit {
            let mut best: Option<(usize, f32)> = None;
            for &candidate in &candidates {
                if selected.contains(&candidate) {
                    continue;
                }
                let file_count = per_file
                    .get(self.chunks[candidate].path.as_path())
                    .copied()
                    .unwrap_or(0);
                if file_count >= self.config.max_hits_per_file.max(1) {
                    continue;
                }
                let relevance = fused[candidate] / max_fused;
                let redundancy = selected
                    .iter()
                    .map(|&chosen| {
                        self.vectors[candidate]
                            .iter()
                            .zip(&self.vectors[chosen])
                            .map(|(a, b)| a * b)
                            .sum::<f32>()
                    })
                    .fold(0.0f32, f32::max);
                let mmr = lambda * relevance - (1.0 - lambda) * redundancy.max(0.0);
                if best.is_none_or(|(_, score)| mmr > score) {
                    best = Some((candidate, mmr));
                }
            }
            let Some((chosen, _)) = best else { break };
            *per_file
                .entry(self.chunks[chosen].path.as_path())
                .or_insert(0) += 1;
            selected.push(chosen);
        }
        // Present in fused-relevance order, not MMR pick order.
        selected.sort_by(|a, b| fused[*b].total_cmp(&fused[*a]));
        selected
            .into_iter()
            .map(|i| Hit {
                chunk: self.chunks[i].clone(),
                score: dense[i],
                lexical: lexical[i],
            })
            .collect()
    }
}

/// Build or refresh the workspace index: re-chunk the given files, reuse
/// persisted vectors for unchanged chunks, embed only what is new, and
/// persist the result (int8 vectors) when configured.
pub fn build_or_refresh(
    http: &ureq::Agent,
    endpoint: &str,
    model: &str,
    workspace: &Path,
    files: &[(PathBuf, String)],
    config: &RetrievalConfig,
) -> Result<Index, String> {
    build_or_refresh_bounded(http, endpoint, model, workspace, files, config, None, &|_| {})
}

/// [`build_or_refresh`] bounded by an overall deadline, reporting
/// indexing progress through `status`. Embedding batches are capped at
/// 8s each; past the deadline the build fails fast so the caller can
/// fall back instead of blocking.
#[allow(clippy::too_many_arguments)]
pub fn build_or_refresh_bounded(
    http: &ureq::Agent,
    endpoint: &str,
    model: &str,
    workspace: &Path,
    files: &[(PathBuf, String)],
    config: &RetrievalConfig,
    deadline: Option<Instant>,
    status: &dyn Fn(&str),
) -> Result<Index, String> {
    let mut chunks: Vec<Chunk> = Vec::new();
    for (path, text) in files {
        chunks.extend(chunk_file_with(path, text, config));
    }
    let chunks = fair_truncate(chunks, MAX_INDEX_CHUNKS);
    // Reuse persisted vectors by content hash.
    let mut cached: HashMap<u64, Vec<f32>> = HashMap::new();
    if config.persist_index {
        let index_file = index_path(workspace);
        let index_size = std::fs::metadata(&index_file).map(|m| m.len()).unwrap_or(0);
        if index_size <= MAX_PERSISTED_INDEX_BYTES
            && let Ok(text) = std::fs::read_to_string(&index_file)
        {
            if let Ok(persisted) = serde_json::from_str::<PersistedIndex>(&text) {
                if persisted.version == 1 && persisted.model == model {
                    for entry in persisted.entries.into_iter().take(MAX_INDEX_CHUNKS * 2) {
                        cached.insert(entry.hash, dequantize(&entry.vector));
                    }
                }
            }
        }
    }
    let mut vectors: Vec<Option<Vec<f32>>> = chunks
        .iter()
        .map(|chunk| cached.get(&chunk.hash).cloned())
        .collect();
    let missing: Vec<usize> = vectors
        .iter()
        .enumerate()
        .filter(|(_, vector)| vector.is_none())
        .map(|(index, _)| index)
        .collect();
    if !missing.is_empty() {
        status(&format!(
            "Indexing {} new/changed chunks for project context…",
            missing.len()
        ));
        let texts: Vec<String> = missing
            .iter()
            .map(|&index| chunks[index].embed_text())
            .collect();
        let embedded = embed_texts_bounded(
            http,
            endpoint,
            model,
            &texts,
            "passage",
            deadline,
            Some(Duration::from_secs(8)),
        )?;
        for (index, vector) in missing.into_iter().zip(embedded) {
            vectors[index] = Some(vector);
        }
    }
    let vectors: Vec<Vec<f32>> = vectors
        .into_iter()
        .map(|vector| vector.unwrap_or_default())
        .collect();
    if config.persist_index {
        let persisted = PersistedIndex {
            version: 1,
            model: model.to_string(),
            workspace: workspace.to_string_lossy().into_owned(),
            entries: chunks
                .iter()
                .zip(&vectors)
                .map(|(chunk, vector)| PersistedEntry {
                    path: chunk.path.to_string_lossy().into_owned(),
                    start_line: chunk.start_line,
                    end_line: chunk.end_line,
                    hash: chunk.hash,
                    text: chunk.text.clone(),
                    vector: quantize(vector),
                })
                .collect(),
        };
        let path = index_path(workspace);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string(&persisted) {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }
    let bm25 = Bm25::build(&chunks);
    Ok(Index {
        chunks,
        vectors,
        bm25,
        config: config.clone(),
    })
}

/// Optional cross-encoder rerank of the top hits. Failure keeps fused order.
pub fn maybe_rerank(
    http: &ureq::Agent,
    endpoint: &str,
    rerank_model: &str,
    query: &str,
    mut hits: Vec<Hit>,
) -> Vec<Hit> {
    if rerank_model.trim().is_empty() || hits.len() < 2 {
        return hits;
    }
    let documents: Vec<String> = hits.iter().map(|hit| hit.chunk.embed_text()).collect();
    let url = format!("{}/rerank", endpoint.trim_end_matches('/'));
    let body = json!({"query": query, "documents": documents});
    // Shared memory first, same body/response shape as HTTP; any failure
    // falls through to the HTTP call, and any failure there keeps the
    // fused order, exactly as before.
    let order = try_shm_request(http, endpoint, SHM_KIND_RERANK, &body)
        .and_then(|payload| parse_rerank_order(&payload, hits.len()))
        .or_else(|| {
            // Rerank is a nicety: never let it stall a turn.
            let mut response = http
                .post(&url)
                .config()
                .timeout_per_call(Some(Duration::from_secs(3)))
                .build()
                .send_json(&body)
                .ok()?;
            let payload = response.body_mut().read_json::<Value>().ok()?;
            parse_rerank_order(&payload, hits.len())
        });
    let Some(order) = order else {
        return hits;
    };
    let mut ranked = Vec::with_capacity(hits.len());
    for index in order {
        ranked.push(hits[index].clone());
    }
    hits = ranked;
    hits
}

/// Collect workspace text files for indexing (bounded, binary/ignored dirs
/// skipped, credential files never indexed).
pub fn collect_workspace_files(
    root: &Path,
    max_files: usize,
    max_bytes: usize,
) -> Vec<(PathBuf, String)> {
    const SKIP_DIRS: &[&str] = &[
        ".git",
        ".termed",
        "target",
        "node_modules",
        "__pycache__",
        ".venv",
        "venv",
        "dist",
        "build",
        ".next",
        "vendor",
    ];
    const SKIP_EXTS: &[&str] = &[
        "mp3",
        "mp4",
        "wav",
        "flac",
        "ogg",
        "m4a",
        "aac",
        "wma",
        "avi",
        "mkv",
        "mov",
        "webm",
        "png",
        "jpg",
        "jpeg",
        "gif",
        "webp",
        "bmp",
        "ico",
        "pdf",
        "zip",
        "tar",
        "gz",
        "7z",
        "rar",
        "exe",
        "dll",
        "so",
        "dylib",
        "pdb",
        "obj",
        "o",
        "a",
        "lib",
        "onnx",
        "bin",
        "pt",
        "pth",
        "safetensors",
        "gguf",
        "db",
        "sqlite",
        "sqlite3",
        "wasm",
        "pyc",
        "class",
        "lock",
    ];
    let mut out = Vec::new();
    let mut total_bytes = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if out.len() >= max_files || total_bytes >= MAX_COLLECTED_BYTES {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if out.len() >= max_files {
                break;
            }
            if crate::credentials::is_private_path(&path) {
                continue;
            }
            if path.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !SKIP_DIRS.contains(&name) && !name.starts_with('.') {
                    stack.push(path);
                }
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if SKIP_EXTS.contains(&ext.as_str()) {
                continue;
            }
            let Ok(meta) = path.metadata() else { continue };
            if meta.len() == 0 || meta.len() > max_bytes as u64 {
                continue;
            }
            if total_bytes + meta.len() as usize > MAX_COLLECTED_BYTES {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&path) {
                if !text.contains('\0') {
                    total_bytes += text.len();
                    out.push((path, text));
                }
            }
        }
    }
    out
}

/// Fingerprint of the workspace file set (paths, sizes, mtimes) so a
/// cached index can be reused across turns without re-reading every file.
fn workspace_fingerprint(root: &Path) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut mix = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    let mut stack = vec![root.to_path_buf()];
    let mut seen = 0usize;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if seen >= 4000 {
                return hash;
            }
            if path.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !matches!(
                    name,
                    ".git" | ".termed" | "target" | "node_modules" | "__pycache__"
                ) && !name.starts_with('.')
                {
                    stack.push(path);
                }
                continue;
            }
            seen += 1;
            mix(path.to_string_lossy().as_bytes());
            if let Ok(meta) = path.metadata() {
                mix(&meta.len().to_le_bytes());
                if let Ok(modified) = meta.modified()
                    && let Ok(since) = modified.duration_since(std::time::UNIX_EPOCH)
                {
                    mix(&since.as_nanos().to_le_bytes());
                }
            }
        }
    }
    hash
}

/// Fuse independent query result lists by chunk identity.  The displayed
/// dense score remains the best original similarity; the fused score is used
/// only for ordering, so it is not misrepresented as a cosine percentage.
fn fuse_query_hits(groups: Vec<Vec<Hit>>, limit: usize) -> Vec<Hit> {
    let mut fused: BTreeMap<u64, (Hit, f64)> = BTreeMap::new();
    for group in groups {
        for (rank, hit) in group.into_iter().enumerate() {
            let entry = fused
                .entry(hit.chunk.hash)
                .or_insert_with(|| (hit.clone(), 0.0));
            entry.1 += 1.0 / (60.0 + rank as f64);
            if hit.score > entry.0.score {
                entry.0 = hit;
            }
        }
    }
    let mut ranked: Vec<(Hit, f64)> = fused.into_values().collect();
    ranked.sort_by(|(a, sa), (b, sb)| {
        sb.total_cmp(sa)
            .then_with(|| a.chunk.path.cmp(&b.chunk.path))
            .then_with(|| a.chunk.start_line.cmp(&b.chunk.start_line))
    });
    ranked
        .into_iter()
        .take(limit)
        .map(|(hit, _)| hit)
        .collect()
}

/// Hard budget for the whole auto-context phase of an agent turn. Past
/// it, retrieval gives up and the caller falls back to keyword snippets
/// instead of the turn sitting under a "scanning" label.
pub const CONTEXT_DEADLINE: Duration = Duration::from_secs(10);

/// Retrieved context snippets for an agent prompt, reusing a cached index
/// while the workspace fingerprint is unchanged. Empty on any failure so
/// callers can fall back to keyword snippets; bounded by
/// [`CONTEXT_DEADLINE`] with per-phase `status` updates so a cold or
/// foreign embedding server never stalls a turn silently.
pub fn context_snippets_cached(
    cache: &mut Option<(u64, std::sync::Arc<Index>)>,
    _http: &ureq::Agent,
    options: &AgentConfig,
    workspace: &Path,
    query: &str,
    status: &dyn Fn(&str),
) -> Vec<String> {
    if !options.retrieval.agent_context || query.trim().is_empty() {
        return Vec::new();
    }
    let deadline = Instant::now() + CONTEXT_DEADLINE;
    // Short timeouts for every context-phase call: the shared agent
    // allows 60s per read, which is how a dead endpoint used to park a
    // turn under the scanning label.
    let bounded = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(2)))
        .timeout_per_call(Some(Duration::from_secs(8)))
        .max_idle_connections(0)
        .build()
        .new_agent();
    let http = &bounded;
    let endpoint = crate::provider::local_endpoint(options);
    let model = crate::local_server::embedding_model_for(&options.embedding_model);
    status("Scanning workspace files…");
    let fingerprint = workspace_fingerprint(workspace);
    let index = match cache {
        Some((cached_fingerprint, index)) if *cached_fingerprint == fingerprint => {
            index.clone()
        }
        _ => {
            let files = collect_workspace_files(workspace, 2000, 512 * 1024);
            if files.is_empty() || Instant::now() >= deadline {
                return Vec::new();
            }
            status(&format!(
                "Indexing {} workspace files for project context…",
                files.len()
            ));
            let Ok(built) = build_or_refresh_bounded(
                http,
                &endpoint,
                &model,
                workspace,
                &files,
                &options.retrieval,
                Some(deadline),
                status,
            ) else {
                return Vec::new();
            };
            if options.onnx.memory.protect_index_and_cache {
                // Long-lived cached index: lock its vectors in RAM
                // (best-effort, capped; see protect_index_memory).
                let _ = protect_index_memory(&built);
            }
            let built = std::sync::Arc::new(built);
            *cache = Some((fingerprint, built.clone()));
            built
        }
    };
    if Instant::now() >= deadline {
        return Vec::new();
    }
    status("Retrieving project context…");
    let query_plan = crate::ai::QueryPlanner::plan(query).unwrap_or_else(|_| {
        crate::ai::QueryPlan {
            queries: vec![query.chars().take(8192).collect()],
            hypothetical: None,
        }
    });
    let mut query_texts = query_plan.queries;
    // HyDE-style expansion: the hypothetical passage is a query hint, never
    // a citation or evidence by itself. Include it as one additional bounded
    // retrieval query so the planner's output is actually used.
    if let Some(hypothetical) = query_plan.hypothetical
        && !query_texts.contains(&hypothetical)
    {
        query_texts.push(hypothetical);
    }
    let Ok(query_vectors) = embed_texts_bounded(
        http,
        &endpoint,
        &model,
        &query_texts,
        "query",
        Some(deadline),
        Some(Duration::from_secs(8)),
    ) else {
        return Vec::new();
    };
    let mut groups = Vec::new();
    for (query_text, query_vector) in query_texts.iter().zip(query_vectors.iter()) {
        groups.push(index.search(query_vector, query_text, 8));
    }
    let hits = if groups.len() == 1 {
        groups.pop().unwrap_or_default()
    } else {
        fuse_query_hits(groups, 8)
    };
    let hits = if Instant::now() < deadline {
        maybe_rerank(http, &endpoint, &options.onnx.rerank_model, query, hits)
    } else {
        hits
    };
    let mut snippets = Vec::new();
    let mut budget = options.retrieval.agent_context_bytes;
    for hit in hits {
        if budget == 0 {
            break;
        }
        let rel = hit
            .chunk
            .path
            .strip_prefix(workspace)
            .unwrap_or(&hit.chunk.path)
            .display();
        let excerpt: String = hit.chunk.text.chars().take(budget).collect();
        budget = budget.saturating_sub(excerpt.len());
        snippets.push(format!(
            "Retrieved context (`{rel}` lines {}-{}, {:.0}% related):\n```\n{excerpt}\n```",
            hit.chunk.start_line + 1,
            hit.chunk.end_line + 1,
            hit.score * 100.0
        ));
    }
    snippets
}

/// One-shot retrieved context without an index cache.
pub fn context_snippets(
    http: &ureq::Agent,
    options: &AgentConfig,
    workspace: &Path,
    query: &str,
) -> Vec<String> {
    context_snippets_cached(&mut None, http, options, workspace, query, &|_| {})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(path: &str, text: &str) -> Chunk {
        Chunk::new(Path::new(path), 0, 0, text.to_string())
    }

    #[test]
    fn chunking_overlaps_and_hashes() {
        let config = RetrievalConfig {
            chunk_bytes: 200,
            chunk_overlap_lines: 2,
            ..Default::default()
        };
        let text = (0..40)
            .map(|i| format!("line {i} with some content here"))
            .collect::<Vec<_>>()
            .join("\n");
        let chunks = chunk_file_with(Path::new("a.rs"), &text, &config);
        assert!(chunks.len() > 2);
        // Overlap: the next chunk starts before the previous one ends.
        assert!(chunks[1].start_line <= chunks[0].end_line);
        assert_ne!(chunks[0].hash, chunks[1].hash);
        let again = chunk_file_with(Path::new("a.rs"), &text, &config);
        assert_eq!(chunks[0].hash, again[0].hash);
    }

    // Regression: a line longer than chunk_bytes used to make the
    // overlap restart retry the same line forever, doubling the chunk
    // vector until allocation aborted (10 GiB). These inputs hung/OOMed
    // on the old code; they must terminate with bounded chunks.
    #[test]
    fn chunking_one_huge_line_terminates_bounded() {
        let config = RetrievalConfig::default();
        let mut text = "x".repeat(100 * 1024);
        text.push_str("\nfn after() {}\n");
        text.push_str(&"normal line\n".repeat(50));
        let chunks = chunk_file_with(Path::new("min.js"), &text, &config);
        assert!(!chunks.is_empty());
        assert!(chunks.len() < 500, "chunk count {}", chunks.len());
        for chunk in &chunks {
            assert!(
                chunk.text.len() <= config.chunk_bytes + 1,
                "chunk of {} bytes exceeds budget",
                chunk.text.len()
            );
        }
        assert!(chunks.iter().any(|c| c.text.contains("fn after")));
    }

    #[test]
    fn chunking_overlap_larger_than_chunk_terminates() {
        let config = RetrievalConfig {
            chunk_bytes: 200,
            chunk_overlap_lines: 64,
            ..Default::default()
        };
        let text = (0..40)
            .map(|i| format!("line {i} with some content here"))
            .collect::<Vec<_>>()
            .join("\n");
        let chunks = chunk_file_with(Path::new("a.rs"), &text, &config);
        assert!(!chunks.is_empty() && chunks.len() < 200);
        assert!(chunks.iter().all(|c| c.text.len() <= 201));
    }

    #[test]
    fn chunking_all_lines_longer_than_budget_terminates() {
        let config = RetrievalConfig::default();
        let text = (0..20)
            .map(|i| format!("{} {i}", "y".repeat(5000)))
            .collect::<Vec<_>>()
            .join("\n");
        let chunks = chunk_file_with(Path::new("gen.rs"), &text, &config);
        assert!(!chunks.is_empty() && chunks.len() < 500);
        assert!(
            chunks
                .iter()
                .all(|c| c.text.len() <= config.chunk_bytes + 1)
        );
        // Multi-byte chars split only at char boundaries.
        let text = "é".repeat(50_000);
        let chunks = chunk_file_with(Path::new("uni.txt"), &text, &config);
        assert!(chunks.iter().all(|c| c.text.len() <= config.chunk_bytes + 1));
    }

    #[test]
    fn tokenize_splits_identifiers() {
        let tokens = tokenize("fn parseHttpResponse(request_id: u64)");
        assert!(tokens.contains(&"parse".to_string()));
        assert!(tokens.contains(&"http".to_string()));
        assert!(tokens.contains(&"response".to_string()));
        assert!(tokens.contains(&"request".to_string()));
        assert!(tokens.contains(&"id".to_string()));
    }

    #[test]
    fn hybrid_search_finds_exact_identifier_and_semantics() {
        let chunks = vec![
            chunk(
                "src/auth.rs",
                "fn validate_session_token(token: &str) -> bool { true }",
            ),
            chunk("src/ui.rs", "fn render_button(label: &str) { draw(label) }"),
            chunk("src/net.rs", "fn open_socket(addr: &str) { connect(addr) }"),
        ];
        let vectors = vec![vec![1.0, 0.0], vec![0.0, 1.0], vec![0.7, 0.7]];
        let bm25 = Bm25::build(&chunks);
        let index = Index {
            chunks,
            vectors,
            bm25,
            config: RetrievalConfig::default(),
        };
        // Lexically exact identifier wins even with a neutral query vector.
        let hits = index.search(&[0.0, 1.0], "validate_session_token", 3);
        assert_eq!(hits[0].chunk.path, PathBuf::from("src/auth.rs"));
        assert!(hits[0].lexical > 0.0);
        // Dense-only ranking still works with hybrid off.
        let dense_index = Index {
            chunks: index.chunks.clone(),
            vectors: index.vectors.clone(),
            bm25: Bm25::build(&index.chunks),
            config: RetrievalConfig {
                hybrid: false,
                ..Default::default()
            },
        };
        let hits = dense_index.search(&[0.0, 1.0], "anything", 3);
        assert_eq!(hits[0].chunk.path, PathBuf::from("src/ui.rs"));
    }

    #[test]
    fn mmr_and_per_file_cap_diversify() {
        let chunks = vec![
            chunk("a.rs", "alpha one"),
            chunk("a.rs", "alpha two"),
            chunk("a.rs", "alpha three"),
            chunk("b.rs", "alpha four"),
        ];
        let vectors = vec![
            vec![1.0, 0.0],
            vec![0.999, 0.045],
            vec![0.998, 0.06],
            vec![0.9, 0.436],
        ];
        let index = Index {
            bm25: Bm25::build(&chunks),
            chunks,
            vectors,
            config: RetrievalConfig {
                max_hits_per_file: 2,
                ..Default::default()
            },
        };
        let hits = index.search(&[1.0, 0.0], "alpha", 4);
        let from_a = hits
            .iter()
            .filter(|hit| hit.chunk.path == PathBuf::from("a.rs"))
            .count();
        assert!(from_a <= 2, "per-file cap holds: {from_a}");
        assert!(
            hits.iter()
                .any(|hit| hit.chunk.path == PathBuf::from("b.rs"))
        );
    }

    #[test]
    fn quantization_round_trips_direction() {
        let vector = vec![0.6, 0.8, 0.0, -0.0];
        let restored = dequantize(&quantize(&vector));
        let dot: f32 = vector.iter().zip(&restored).map(|(a, b)| a * b).sum();
        assert!(dot > 0.999, "dot {dot}");
    }

    #[test]
    fn base64_vectors_parse() {
        // 1.0f32 LE = 00 00 80 3f -> "AACAPw=="
        let parsed = parse_embedding(&json!("AACAPw==")).unwrap();
        assert_eq!(parsed, vec![1.0]);
        let parsed = parse_embedding(&json!([0.5, -0.5])).unwrap();
        assert_eq!(parsed, vec![0.5, -0.5]);
    }

    // -- shared-memory IPC ------------------------------------------------

    fn temp_segment(name: &str, len: usize) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "termed-shm-{name}-{}-{unique}.segment",
            std::process::id()
        ));
        let header = ShmHeader {
            magic: SHM_MAGIC,
            version: SHM_VERSION,
            state: SHM_STATE_IDLE,
            kind: 0,
            sequence: 0,
            payload_len: 0,
            capacity: (len - SHM_HEADER_LEN) as u32,
            reserved: 0,
        };
        use std::io::Write;
        let mut file = std::fs::File::create(&path).unwrap();
        file.set_len(len as u64).unwrap();
        file.write_all(&header.encode()).unwrap();
        path
    }

    #[test]
    fn shm_header_encode_decode_round_trips() {
        let header = ShmHeader {
            magic: SHM_MAGIC,
            version: SHM_VERSION,
            state: SHM_STATE_REQUEST,
            kind: SHM_KIND_RERANK,
            sequence: 0x0123_4567_89AB_CDEF,
            payload_len: 1234,
            capacity: (SHM_SEGMENT_LEN - SHM_HEADER_LEN) as u32,
            reserved: 7,
        };
        let bytes = header.encode();
        // Little-endian spot checks against the wire format.
        assert_eq!(&bytes[0..4], &SHM_MAGIC.to_le_bytes());
        assert_eq!(bytes[8], SHM_STATE_REQUEST as u8);
        assert_eq!(bytes[12], SHM_KIND_RERANK as u8);
        assert_eq!(&bytes[16..24], &header.sequence.to_le_bytes());
        assert!(bytes[36..].iter().all(|byte| *byte == 0), "padding zeroed");
        assert_eq!(ShmHeader::decode(&bytes), Some(header));
        assert_eq!(ShmHeader::decode(&bytes[..32]), None);
    }

    #[test]
    fn shm_discovery_parses_healthz() {
        assert_eq!(
            parse_shm_segment(&json!({"status": "ok", "shm_segment": "/tmp/seg.bin"})),
            Some(PathBuf::from("/tmp/seg.bin"))
        );
        assert_eq!(parse_shm_segment(&json!({"shm_segment": null})), None);
        assert_eq!(parse_shm_segment(&json!({"status": "ok"})), None);
        assert_eq!(parse_shm_segment(&json!({"shm_segment": "  "})), None);
        assert!(is_loopback_endpoint("http://127.0.0.1:9090/v1"));
        assert!(is_loopback_endpoint("http://localhost:9090/v1"));
        assert!(is_loopback_endpoint("http://[::1]:9090/v1"));
        assert!(!is_loopback_endpoint("https://127.0.0.1:9090/v1"));
        assert!(!is_loopback_endpoint("http://example.com:9090/v1"));
    }

    #[test]
    fn shm_client_round_trips_with_fake_server() {
        let path = temp_segment("roundtrip", SHM_SEGMENT_LEN);
        let server_path = path.clone();
        let server = std::thread::spawn(move || {
            let mapping = ShmMapping::open(&server_path).unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                assert!(Instant::now() < deadline, "fake server saw no request");
                if mapping.read_u32(SHM_OFF_STATE) == SHM_STATE_REQUEST {
                    break;
                }
                std::thread::sleep(Duration::from_micros(100));
            }
            fence(Ordering::SeqCst);
            assert_eq!(mapping.read_u32(SHM_OFF_KIND), SHM_KIND_EMBEDDINGS);
            let sequence = mapping.read_u64(SHM_OFF_SEQUENCE);
            assert_ne!(sequence, 0);
            let payload_len = mapping.read_u32(SHM_OFF_PAYLOAD_LEN) as usize;
            let request: Value =
                serde_json::from_slice(&mapping.read_payload(payload_len)).unwrap();
            let inputs = request["input"].as_array().unwrap();
            assert_eq!(request["encoding_format"], "base64");
            let data: Vec<Value> = inputs
                .iter()
                .enumerate()
                .map(|(index, _)| json!({"index": index, "embedding": [0.6, 0.8]}))
                .collect();
            let response = serde_json::to_vec(&json!({"data": data})).unwrap();
            mapping.write_payload(&response);
            mapping.write_u64(SHM_OFF_SEQUENCE, sequence);
            mapping.write_u32(SHM_OFF_PAYLOAD_LEN, response.len() as u32);
            fence(Ordering::SeqCst);
            mapping.write_u32(SHM_OFF_STATE, SHM_STATE_RESPONSE);
            fence(Ordering::SeqCst);
            mapping.flush();
        });
        let body = json!({
            "model": "test-encoder",
            "input": ["alpha", "beta"],
            "input_type": "passage",
            "encoding_format": "base64",
        });
        let payload = shm_request(&path, SHM_KIND_EMBEDDINGS, &body, SHM_TIMEOUT)
            .unwrap_or_else(|failure| panic!("shm roundtrip failed: {}", failure.message));
        server.join().unwrap();
        let vectors = parse_embeddings_payload(&payload).unwrap();
        assert_eq!(vectors, vec![vec![0.6, 0.8], vec![0.6, 0.8]]);
        // Client reset the segment to idle for the next caller.
        let mapping = ShmMapping::open(&path).unwrap();
        assert_eq!(mapping.read_u32(SHM_OFF_STATE), SHM_STATE_IDLE);
        drop(mapping);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn shm_stale_sequence_response_times_out() {
        let path = temp_segment("stale", 64 * 1024);
        let server_path = path.clone();
        let server = std::thread::spawn(move || {
            let mapping = ShmMapping::open(&server_path).unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                assert!(Instant::now() < deadline, "fake server saw no request");
                if mapping.read_u32(SHM_OFF_STATE) == SHM_STATE_REQUEST {
                    break;
                }
                std::thread::sleep(Duration::from_micros(100));
            }
            // Answer with somebody else's sequence: the client must
            // ignore it and time out (then fall back to HTTP), never
            // accept the stale payload.
            let response = serde_json::to_vec(&json!({"data": []})).unwrap();
            mapping.write_payload(&response);
            mapping.write_u64(
                SHM_OFF_SEQUENCE,
                mapping.read_u64(SHM_OFF_SEQUENCE).wrapping_add(999),
            );
            mapping.write_u32(SHM_OFF_PAYLOAD_LEN, response.len() as u32);
            fence(Ordering::SeqCst);
            mapping.write_u32(SHM_OFF_STATE, SHM_STATE_RESPONSE);
        });
        let started = Instant::now();
        let result = shm_request(
            &path,
            SHM_KIND_EMBEDDINGS,
            &json!({"model": "m", "input": ["alpha"]}),
            Duration::from_millis(200),
        );
        server.join().unwrap();
        let failure = result.expect_err("stale sequence must not be accepted");
        assert!(
            failure.message.contains("timed out"),
            "unexpected failure: {}",
            failure.message
        );
        assert!(failure.evict, "timeout evicts the discovery cache entry");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "timeout path must stay bounded"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn shm_oversize_payload_is_rejected_without_touching_segment() {
        // 4 KiB segment => 4032 bytes of payload capacity.
        let path = temp_segment("oversize", 4096);
        let body = json!({"model": "m", "input": ["x".repeat(8192)]});
        let failure = shm_request(&path, SHM_KIND_EMBEDDINGS, &body, SHM_TIMEOUT)
            .expect_err("oversize payload must be rejected");
        assert!(
            failure.message.contains("exceeds segment capacity"),
            "unexpected failure: {}",
            failure.message
        );
        assert!(!failure.evict, "oversize says nothing about segment health");
        let mapping = ShmMapping::open(&path).unwrap();
        assert_eq!(
            mapping.read_u32(SHM_OFF_STATE),
            SHM_STATE_IDLE,
            "rejected request never claimed the segment"
        );
        drop(mapping);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn protect_index_memory_is_best_effort_and_capped() {
        assert!(!should_lock_index_bytes(0));
        assert!(should_lock_index_bytes(1));
        assert!(should_lock_index_bytes(MAX_PROTECTED_INDEX_BYTES));
        assert!(!should_lock_index_bytes(MAX_PROTECTED_INDEX_BYTES + 1));
        let chunks = vec![chunk("a.rs", "alpha"), chunk("b.rs", "beta")];
        let index = Index {
            bm25: Bm25::build(&chunks),
            chunks,
            vectors: vec![vec![1.0, 0.0], vec![0.0, 1.0]],
            config: RetrievalConfig::default(),
        };
        // Result depends on the host's memlock rlimit / working-set
        // quota; the contract is only that it never panics or blocks.
        let locked = protect_index_memory(&index);
        println!("protect_index_memory small index: {locked}");
        let empty = Index {
            chunks: Vec::new(),
            vectors: Vec::new(),
            bm25: Bm25::build(&[]),
            config: RetrievalConfig::default(),
        };
        assert!(!protect_index_memory(&empty));
    }

    /// HTTP responder that stalls `delay` before answering, like a cold
    /// or foreign server that accepts connections and then hangs.
    fn slow_server(delay: Duration) -> u16 {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                std::thread::spawn(move || {
                    let mut buf = [0u8; 8192];
                    let _ = stream.read(&mut buf);
                    std::thread::sleep(delay);
                    let body = "Unsupported method";
                    let _ = stream.write_all(
                        format!(
                            "HTTP/1.1 501 Unsupported method\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    );
                });
            }
        });
        port
    }

    #[test]
    fn bounded_embedding_call_times_out_fast() {
        let port = slow_server(Duration::from_secs(30));
        let http = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent();
        let started = Instant::now();
        let result = embed_texts_bounded(
            &http,
            &format!("http://127.0.0.1:{port}/v1"),
            "test-encoder",
            &["alpha".to_string()],
            "query",
            Some(Instant::now() + Duration::from_millis(300)),
            Some(Duration::from_millis(300)),
        );
        assert!(result.is_err());
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "bounded call took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn context_phase_falls_back_fast_with_status_phases() {
        // Foreign server on the configured endpoint: retrieval must give
        // up well inside the deadline (keyword fallback upstream) and
        // report its phases instead of sitting under one label.
        let port = slow_server(Duration::from_millis(50));
        let workspace = std::env::temp_dir().join(format!(
            "termed-context-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::write(
            workspace.join("main.rs"),
            "fn session_token_validation() {}\n",
        )
        .unwrap();
        let options = AgentConfig {
            local_endpoint: format!("http://127.0.0.1:{port}/v1"),
            ..Default::default()
        };
        let http = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent();
        let phases = std::sync::Mutex::new(Vec::new());
        let started = Instant::now();
        let snippets = context_snippets_cached(
            &mut None,
            &http,
            &options,
            &workspace,
            "session token validation",
            &|text| phases.lock().unwrap().push(text.to_string()),
        );
        assert!(snippets.is_empty());
        assert!(
            started.elapsed() < CONTEXT_DEADLINE,
            "context phase took {:?}",
            started.elapsed()
        );
        let phases = phases.into_inner().unwrap();
        assert!(
            phases.iter().any(|p| p.contains("Scanning")),
            "{phases:?}"
        );
        assert!(
            phases.iter().any(|p| p.contains("Indexing")),
            "{phases:?}"
        );
        let _ = std::fs::remove_dir_all(&workspace);
    }
}
