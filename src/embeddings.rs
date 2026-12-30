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

use std::collections::HashMap;
use std::path::{Path, PathBuf};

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

/// Split a file into embeddable chunks at line boundaries, preferring to
/// break after a blank line or a closing brace so a chunk is usually one
/// item. Consecutive chunks overlap by `chunk_overlap_lines` so a definition
/// split across a boundary is still retrievable whole.
pub fn chunk_file_with(path: &Path, text: &str, config: &RetrievalConfig) -> Vec<Chunk> {
    let max_bytes = config.chunk_bytes.max(200);
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut current = String::new();
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        let natural = line.trim().is_empty() || line.trim_end().ends_with('}');
        if !current.is_empty() && current.len() + line.len() + 1 > max_bytes {
            out.push(Chunk::new(
                path,
                start,
                i.saturating_sub(1),
                std::mem::take(&mut current),
            ));
            // Overlap: restart a few lines before the boundary.
            let overlap = config.chunk_overlap_lines.min(i - start);
            start = i - overlap;
            for prev in &lines[start..i] {
                current.push_str(prev);
                current.push('\n');
            }
            continue;
        }
        current.push_str(line);
        if i + 1 < lines.len() {
            current.push('\n');
        }
        if natural && current.len() > max_bytes / 2 {
            out.push(Chunk::new(path, start, i, std::mem::take(&mut current)));
            let overlap = config.chunk_overlap_lines.min(i + 1 - start);
            start = i + 1 - overlap;
            for prev in &lines[start..=i] {
                current.push_str(prev);
                current.push('\n');
            }
        }
        i += 1;
    }
    if !current.trim().is_empty() {
        out.push(Chunk::new(
            path,
            start,
            lines.len().saturating_sub(1),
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
    let mut out: Vec<Vec<f32>> = Vec::with_capacity(texts.len());
    for batch in texts.chunks(EMBED_BATCH) {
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
        for (attempt, body) in attempts.iter().enumerate() {
            match http.post(&url).send_json(body) {
                Ok(mut response) => {
                    let payload: Value = response
                        .body_mut()
                        .read_json()
                        .map_err(|e| format!("embedding response unreadable: {e}"))?;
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
                    batch_vectors = Some(indexed.into_iter().map(|(_, v)| v).collect());
                    break;
                }
                Err(ureq::Error::StatusCode(400)) if attempt == 0 => {
                    last_error = "server rejected extended embedding options".into();
                    continue;
                }
                Err(e) => {
                    return Err(format!(
                        "local ONNX embeddings unavailable at {endpoint} ({e}). \
                         The server starts automatically with termed; fetch the \
                         models ahead of time with `termed --local-prefetch`."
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
    let mut chunks: Vec<Chunk> = Vec::new();
    for (path, text) in files {
        chunks.extend(chunk_file_with(path, text, config));
    }
    let chunks = fair_truncate(chunks, MAX_INDEX_CHUNKS);
    // Reuse persisted vectors by content hash.
    let mut cached: HashMap<u64, Vec<f32>> = HashMap::new();
    if config.persist_index {
        if let Ok(text) = std::fs::read_to_string(index_path(workspace)) {
            if let Ok(persisted) = serde_json::from_str::<PersistedIndex>(&text) {
                if persisted.version == 1 && persisted.model == model {
                    for entry in persisted.entries {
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
        let texts: Vec<String> = missing
            .iter()
            .map(|&index| chunks[index].embed_text())
            .collect();
        let embedded = embed_texts(http, endpoint, model, &texts, "passage")?;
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
    let Ok(mut response) = http.post(&url).send_json(&body) else {
        return hits;
    };
    let Ok(payload) = response.body_mut().read_json::<Value>() else {
        return hits;
    };
    let Some(results) = payload.get("results").and_then(Value::as_array) else {
        return hits;
    };
    let mut order: Vec<usize> = results
        .iter()
        .filter_map(|item| item.get("index").and_then(Value::as_u64))
        .map(|index| index as usize)
        .filter(|index| *index < hits.len())
        .collect();
    if order.len() != hits.len() {
        return hits;
    }
    order.dedup();
    if order.len() != hits.len() {
        return hits;
    }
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
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if out.len() >= max_files {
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
            if let Ok(text) = std::fs::read_to_string(&path) {
                if !text.contains('\0') {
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

/// Retrieved context snippets for an agent prompt, reusing a cached index
/// while the workspace fingerprint is unchanged. Empty on any failure so
/// callers can fall back to keyword snippets; never blocks a turn on error.
pub fn context_snippets_cached(
    cache: &mut Option<(u64, std::sync::Arc<Index>)>,
    http: &ureq::Agent,
    options: &AgentConfig,
    workspace: &Path,
    query: &str,
) -> Vec<String> {
    if !options.retrieval.agent_context || query.trim().is_empty() {
        return Vec::new();
    }
    let endpoint = crate::provider::local_endpoint(options);
    let model = crate::local_server::embedding_model_for(&options.embedding_model);
    let fingerprint = workspace_fingerprint(workspace);
    let index = match cache {
        Some((cached_fingerprint, index)) if *cached_fingerprint == fingerprint => index.clone(),
        _ => {
            let files = collect_workspace_files(workspace, 2000, 512 * 1024);
            if files.is_empty() {
                return Vec::new();
            }
            let Ok(built) = build_or_refresh(
                http,
                &endpoint,
                &model,
                workspace,
                &files,
                &options.retrieval,
            ) else {
                return Vec::new();
            };
            let built = std::sync::Arc::new(built);
            *cache = Some((fingerprint, built.clone()));
            built
        }
    };
    let Ok(query_vectors) = embed_texts(http, &endpoint, &model, &[query.to_string()], "query")
    else {
        return Vec::new();
    };
    let Some(query_vector) = query_vectors.into_iter().next() else {
        return Vec::new();
    };
    let hits = index.search(&query_vector, query, 8);
    let hits = maybe_rerank(http, &endpoint, &options.onnx.rerank_model, query, hits);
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
    context_snippets_cached(&mut None, http, options, workspace, query)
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
}
