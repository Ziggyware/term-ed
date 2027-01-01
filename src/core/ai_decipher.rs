//! Universal Structure Decipher (Michael-ordered 2026-12-31).
//! Spec: docs/universal-structure-decipher.md.
//!
//! All content is treated identically — no file-type or language logic.
//! Important character sequences are discovered mathematically, embeddings
//! add the semantic layer, and the computational core is sparse tensor
//! calculus.
//!
//! Tensor formulation: content is a sparse order-3 tensor
//! T[position, symbol, scale] where position indexes windows over the
//! buffer, symbol indexes the discovered alphabet (characters / hashed
//! n-grams), and scale indexes window sizes (powers of two). Only
//! nonzeros are stored (coordinate format). Structure extraction is
//! sparse contraction of T against scale/symbol fibers; similarity is a
//! top-k sparse product T x T^T restricted to shared symbols; the
//! dominant structure is the leading low-rank (CP-style rank-1..k)
//! approximation obtained by power iteration on the sparse unfolding —
//! never densified, cost scales with nonzeros.

use std::collections::HashMap;

// ---------- Sparse tensor core (coordinate format) ----------

/// Sparse order-3 tensor in coordinate (COO) format: nonzeros only.
#[derive(Debug, Clone, Default)]
pub struct SparseTensor {
    pub dims: [usize; 3], // [positions, symbols, scales]
    pub coords: Vec<[usize; 3]>,
    pub values: Vec<f32>,
}

impl SparseTensor {
    pub fn new(dims: [usize; 3]) -> Self {
        Self { dims, coords: Vec::new(), values: Vec::new() }
    }
    pub fn push(&mut self, c: [usize; 3], v: f32) {
        if v != 0.0 {
            self.coords.push(c);
            self.values.push(v);
        }
    }
    pub fn nnz(&self) -> usize {
        self.values.len()
    }
    pub fn density(&self) -> f64 {
        let total = self.dims.iter().product::<usize>().max(1) as f64;
        self.nnz() as f64 / total
    }
    /// Contract over `mode`, returning the dense fiber sums for the
    /// remaining modes flattened (mode-`mode` matricization row sums).
    pub fn contract_mode(&self, mode: usize) -> Vec<f32> {
        let mut out = vec![0f32; self.dims[mode]];
        for (c, v) in self.coords.iter().zip(&self.values) {
            out[c[mode]] += v;
        }
        out
    }
    /// Sparse unfolding to a position x symbol matrix (scales summed):
    /// returned as rows of (symbol, value) pairs, sorted by symbol.
    pub fn unfold_position_symbol(&self) -> Vec<Vec<(usize, f32)>> {
        let mut rows: Vec<HashMap<usize, f32>> = vec![HashMap::new(); self.dims[0]];
        for (c, v) in self.coords.iter().zip(&self.values) {
            *rows[c[0]].entry(c[1]).or_insert(0.0) += v;
        }
        rows.into_iter()
            .map(|m| {
                let mut r: Vec<(usize, f32)> = m.into_iter().collect();
                r.sort_by_key(|(s, _)| *s);
                r
            })
            .collect()
    }
}

/// Top-k sparse similarity: for each row, cosine similarity against all
/// rows sharing at least one symbol (inverted index over nonzeros only).
/// Returns per-row (other_row, cosine) sorted descending, truncated to k.
pub fn topk_sparse_similarity(rows: &[Vec<(usize, f32)>], k: usize) -> Vec<Vec<(usize, f32)>> {
    let norms: Vec<f32> = rows
        .iter()
        .map(|r| r.iter().map(|(_, v)| v * v).sum::<f32>().sqrt().max(1e-9))
        .collect();
    let mut index: HashMap<usize, Vec<(usize, f32)>> = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        for (s, v) in row {
            index.entry(*s).or_default().push((i, *v));
        }
    }
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            let mut acc: HashMap<usize, f32> = HashMap::new();
            for (s, v) in row {
                if let Some(postings) = index.get(s) {
                    for (j, w) in postings {
                        if *j != i {
                            *acc.entry(*j).or_insert(0.0) += v * w;
                        }
                    }
                }
            }
            let mut sims: Vec<(usize, f32)> = acc
                .into_iter()
                .map(|(j, d)| (j, d / (norms[i] * norms[j])))
                .collect();
            sims.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            sims.truncate(k);
            sims
        })
        .collect()
}

/// Leading singular vectors of the sparse unfolding via power iteration
/// (rank-1 low-rank approximation; deflate externally for higher rank).
/// Returns (left, right, sigma): dominant position/symbol structure.
pub fn power_iteration_rank1(
    rows: &[Vec<(usize, f32)>],
    n_symbols: usize,
    iters: usize,
) -> (Vec<f32>, Vec<f32>, f32) {
    let mut v = vec![1.0f32; n_symbols.max(1)];
    let mut u = vec![0f32; rows.len()];
    for _ in 0..iters.max(1) {
        // u = A v (sparse matvec over nonzeros)
        for (i, row) in rows.iter().enumerate() {
            u[i] = row.iter().map(|(s, w)| w * v.get(*s).copied().unwrap_or(0.0)).sum();
        }
        // v = A^T u
        let mut nv = vec![0f32; n_symbols.max(1)];
        for (i, row) in rows.iter().enumerate() {
            for (s, w) in row {
                if *s < nv.len() {
                    nv[*s] += w * u[i];
                }
            }
        }
        let norm = nv.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
        v = nv.iter().map(|x| x / norm).collect();
    }
    for (i, row) in rows.iter().enumerate() {
        u[i] = row.iter().map(|(s, w)| w * v.get(*s).copied().unwrap_or(0.0)).sum();
    }
    let sigma = u.iter().map(|x| x * x).sum::<f32>().sqrt();
    if sigma > 0.0 {
        for x in &mut u {
            *x /= sigma;
        }
    }
    (u, v, sigma)
}

// ---------- Universal structure detection ----------

#[derive(Debug, Clone)]
pub struct Sequence {
    pub start_char: usize,
    pub end_char: usize,
    pub start_line: usize,
    pub end_line: usize,
    pub words: usize,
    pub kind: &'static str, // "delimiter" | "repetition" | "entropy-block"
    pub importance: f64,    // minimum-description-length score
}

#[derive(Debug, Clone)]
pub struct DelimiterPair {
    pub open: char,
    pub close: char,
    pub balance_ratio: f64, // 1.0 = perfectly balanced
    pub max_depth: usize,
    pub spans: usize,
}

/// Discover delimiter pairs statistically: candidate open/close characters
/// whose counts balance and whose nesting never goes negative when scanned
/// in order. No prior knowledge of which characters delimit.
pub fn discover_delimiters(text: &str) -> Vec<DelimiterPair> {
    let chars: Vec<char> = text.chars().collect();
    let mut counts: HashMap<char, usize> = HashMap::new();
    for c in &chars {
        if !c.is_alphanumeric() && !c.is_whitespace() {
            *counts.entry(*c).or_insert(0) += 1;
        }
    }
    let candidates: Vec<char> = counts.keys().copied().collect();
    let mut out = Vec::new();
    for &open in &candidates {
        for &close in &candidates {
            if open == close {
                continue;
            }
            let (co, cc) = (counts[&open] as f64, counts[&close] as f64);
            if co < 2.0 || cc < 2.0 {
                continue;
            }
            let ratio = co.min(cc) / co.max(cc);
            if ratio < 0.7 {
                continue;
            }
            // Nesting scan: depth must stay >= 0 and return near 0.
            let (mut depth, mut max_depth, mut spans, mut negative) = (0i64, 0i64, 0usize, 0usize);
            for c in &chars {
                if *c == open {
                    if depth == 0 {
                        spans += 1;
                    }
                    depth += 1;
                    max_depth = max_depth.max(depth);
                } else if *c == close {
                    depth -= 1;
                    if depth < 0 {
                        negative += 1;
                        depth = 0;
                    }
                }
            }
            if negative as f64 > 0.05 * cc || max_depth < 1 {
                continue;
            }
            out.push(DelimiterPair {
                open,
                close,
                balance_ratio: ratio,
                max_depth: max_depth as usize,
                spans,
            });
        }
    }
    out.sort_by(|a, b| {
        (b.balance_ratio * b.spans as f64)
            .partial_cmp(&(a.balance_ratio * a.spans as f64))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out.truncate(8);
    out
}

fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (i, c) in text.char_indices() {
        if c == '\n' {
            starts.push(i + 1);
        }
    }
    starts
}

fn line_of(starts: &[usize], byte: usize) -> usize {
    starts.partition_point(|s| *s <= byte).saturating_sub(1)
}

/// Extract delimiter-bounded sequences using discovered pairs.
pub fn delimiter_sequences(text: &str, pairs: &[DelimiterPair]) -> Vec<Sequence> {
    let starts = line_starts(text);
    let mut seqs = Vec::new();
    for pair in pairs.iter().take(3) {
        let mut stack: Vec<usize> = Vec::new();
        for (byte, c) in text.char_indices() {
            if c == pair.open {
                stack.push(byte);
            } else if c == pair.close {
                if let Some(open_byte) = stack.pop() {
                    let span = &text[open_byte..=byte.min(text.len().saturating_sub(1))];
                    seqs.push(Sequence {
                        start_char: text[..open_byte].chars().count(),
                        end_char: text[..byte].chars().count(),
                        start_line: line_of(&starts, open_byte),
                        end_line: line_of(&starts, byte),
                        words: span.split_whitespace().count(),
                        kind: "delimiter",
                        importance: mdl_importance(span, text.len()),
                    });
                }
            }
        }
    }
    seqs
}

/// Minimum-description-length importance: how much treating this span as a
/// unit compresses the whole — approximated by span length weighted by
/// internal repetitiveness (1 - unique/total symbols).
pub fn mdl_importance(span: &str, total_len: usize) -> f64 {
    if span.is_empty() || total_len == 0 {
        return 0.0;
    }
    let total = span.chars().count() as f64;
    let unique: std::collections::HashSet<char> = span.chars().collect();
    let repetitiveness = 1.0 - (unique.len() as f64 / total.max(1.0));
    (total / total_len as f64) * (0.25 + repetitiveness)
}

/// Shannon entropy (bits/char) of a slice.
pub fn entropy(s: &str) -> f64 {
    let mut counts: HashMap<char, usize> = HashMap::new();
    let mut n = 0usize;
    for c in s.chars() {
        *counts.entry(c).or_insert(0) += 1;
        n += 1;
    }
    if n == 0 {
        return 0.0;
    }
    counts
        .values()
        .map(|c| {
            let p = *c as f64 / n as f64;
            -p * p.log2()
        })
        .sum()
}

/// Entropy change-points: line indices where the character-distribution
/// entropy of adjacent windows shifts sharply — a structural boundary
/// regardless of format.
pub fn entropy_change_points(text: &str, window_lines: usize, threshold: f64) -> Vec<usize> {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() < window_lines * 2 + 1 {
        return Vec::new();
    }
    let mut points = Vec::new();
    let mut i = window_lines;
    while i + window_lines <= lines.len() {
        let before = entropy(&lines[i - window_lines..i].join("\n"));
        let after = entropy(&lines[i..i + window_lines].join("\n"));
        if (after - before).abs() >= threshold {
            points.push(i);
            i += window_lines; // non-maximum suppression
        } else {
            i += 1;
        }
    }
    points
}

/// Repetition period by autocorrelation of line-shape signatures
/// (length + indent): the lag with peak correlation is the repeating
/// unit size in lines, discovered not declared.
pub fn repetition_period(text: &str, max_lag: usize) -> Option<(usize, f64)> {
    let sig: Vec<f64> = text
        .lines()
        .map(|l| {
            let indent = l.len() - l.trim_start().len();
            (l.len() as f64) + 10.0 * indent as f64
        })
        .collect();
    if sig.len() < 8 {
        return None;
    }
    let mean = sig.iter().sum::<f64>() / sig.len() as f64;
    let var: f64 = sig.iter().map(|x| (x - mean).powi(2)).sum();
    if var <= 0.0 {
        return None;
    }
    let mut best: Option<(usize, f64)> = None;
    for lag in 1..=max_lag.min(sig.len() / 2) {
        let cov: f64 = (0..sig.len() - lag)
            .map(|i| (sig[i] - mean) * (sig[i + lag] - mean))
            .sum();
        let corr = cov / var;
        if best.map(|(_, c)| corr > c).unwrap_or(true) {
            best = Some((lag, corr));
        }
    }
    best.filter(|(_, c)| *c > 0.3)
}

/// Full decipher pass over a buffer.
#[derive(Debug, Clone, Default)]
pub struct Decipher {
    pub lines: usize,
    pub chars: usize,
    pub delimiters: Vec<DelimiterPair>,
    pub sequences: Vec<Sequence>,
    pub change_points: Vec<usize>,
    pub repetition: Option<(usize, f64)>,
    pub tensor_nnz: usize,
    pub tensor_density: f64,
    pub dominant_sigma: f32,
}

pub fn decipher(text: &str) -> Decipher {
    let delimiters = discover_delimiters(text);
    let mut sequences = delimiter_sequences(text, &delimiters);
    let change_points = entropy_change_points(text, 8, 0.35);
    // Entropy blocks between change-points become sequences too.
    let lines: Vec<&str> = text.lines().collect();
    let starts = line_starts(text);
    let mut bounds: Vec<usize> = vec![0];
    bounds.extend(change_points.iter().copied());
    bounds.push(lines.len());
    for w in bounds.windows(2) {
        if w[1] > w[0] + 4 {
            let span = lines[w[0]..w[1]].join("\n");
            sequences.push(Sequence {
                start_char: starts.get(w[0]).copied().unwrap_or(0),
                end_char: starts.get(w[1]).copied().unwrap_or(text.len()),
                start_line: w[0],
                end_line: w[1].saturating_sub(1),
                words: span.split_whitespace().count(),
                kind: "entropy-block",
                importance: mdl_importance(&span, text.len()),
            });
        }
    }
    sequences.sort_by(|a, b| {
        b.importance
            .partial_cmp(&a.importance)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    sequences.truncate(200);
    // Sparse tensor: position = line windows, symbol = hashed char,
    // scale = window size bucket.
    let tensor = build_tensor(text);
    let rows = tensor.unfold_position_symbol();
    let (_, _, sigma) = power_iteration_rank1(&rows, tensor.dims[1], 24);
    Decipher {
        lines: lines.len(),
        chars: text.chars().count(),
        delimiters,
        sequences,
        change_points,
        repetition: repetition_period(text, 64),
        tensor_nnz: tensor.nnz(),
        tensor_density: tensor.density(),
        dominant_sigma: sigma,
    }
}

/// Build T[position, symbol, scale]: positions are 16-line windows,
/// symbols are characters hashed into 256 buckets, scales are window
/// sizes 1/4/16 lines (symbol counts aggregated per scale).
pub fn build_tensor(text: &str) -> SparseTensor {
    let lines: Vec<&str> = text.lines().collect();
    let window = 16usize;
    let positions = (lines.len() + window - 1) / window.max(1);
    let mut t = SparseTensor::new([positions.max(1), 256, 3]);
    for (li, line) in lines.iter().enumerate() {
        let pos = li / window;
        let mut counts: HashMap<usize, f32> = HashMap::new();
        for c in line.chars() {
            *counts.entry((c as usize) % 256).or_insert(0.0) += 1.0;
        }
        for (sym, n) in counts {
            t.push([pos, sym, 0], n);
            if li % 4 == 0 {
                t.push([pos, sym, 1], n);
            }
            if li % 16 == 0 {
                t.push([pos, sym, 2], n);
            }
        }
    }
    t
}

// ---------- Embedding layer ----------

pub const EMBED_DIM: usize = 128;

/// Deterministic hashed n-gram embedding fallback, used only when no
/// model vectors are supplied. Labeled honestly wherever surfaced: this
/// captures lexical similarity, not model semantics.
pub fn hashed_embedding(text: &str) -> Vec<f32> {
    let mut v = vec![0f32; EMBED_DIM];
    let bytes = text.as_bytes();
    for w in bytes.windows(3) {
        let h = (w[0] as usize * 73856093) ^ (w[1] as usize * 19349663) ^ (w[2] as usize * 83492791);
        v[h % EMBED_DIM] += 1.0;
    }
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    v.iter().map(|x| x / norm).collect()
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let dot: f32 = (0..n).map(|i| a[i] * b[i]).sum();
    let na = a.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    let nb = b.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    dot / (na * nb)
}

/// Window embeddings over the buffer (model vectors may be supplied by the
/// caller; `None` uses the hashed fallback).
pub fn window_embeddings(text: &str, window_lines: usize, model: Option<&[Vec<f32>]>) -> Vec<Vec<f32>> {
    if let Some(m) = model {
        if !m.is_empty() {
            return m.to_vec();
        }
    }
    let lines: Vec<&str> = text.lines().collect();
    lines
        .chunks(window_lines.max(1))
        .map(|c| hashed_embedding(&c.join("\n")))
        .collect()
}

/// Semantic change-points: window indices where cosine similarity to the
/// previous window drops below `floor` — topic shifted.
pub fn semantic_change_points(embeddings: &[Vec<f32>], floor: f32) -> Vec<usize> {
    embeddings
        .windows(2)
        .enumerate()
        .filter(|(_, w)| cosine(&w[0], &w[1]) < floor)
        .map(|(i, _)| i + 1)
        .collect()
}

/// Anomaly score per window: 1 - mean cosine to all other windows.
/// The span far from everything around it is the landing-worthy anomaly.
pub fn anomaly_scores(embeddings: &[Vec<f32>]) -> Vec<f32> {
    embeddings
        .iter()
        .enumerate()
        .map(|(i, e)| {
            if embeddings.len() < 2 {
                return 0.0;
            }
            let mean: f32 = embeddings
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, o)| cosine(e, o))
                .sum::<f32>()
                / (embeddings.len() - 1) as f32;
            1.0 - mean
        })
        .collect()
}

/// Greedy clustering by cosine threshold; returns cluster id per window.
pub fn cluster(embeddings: &[Vec<f32>], threshold: f32) -> Vec<usize> {
    let mut centroids: Vec<Vec<f32>> = Vec::new();
    embeddings
        .iter()
        .map(|e| {
            for (id, c) in centroids.iter().enumerate() {
                if cosine(e, c) >= threshold {
                    return id;
                }
            }
            centroids.push(e.clone());
            centroids.len() - 1
        })
        .collect()
}

/// Intent matching: window most similar to where the user last read.
pub fn intent_match(embeddings: &[Vec<f32>], intent: &[f32], after: usize) -> Option<usize> {
    embeddings
        .iter()
        .enumerate()
        .skip(after + 1)
        .max_by(|a, b| {
            cosine(a.1, intent)
                .partial_cmp(&cosine(b.1, intent))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(i, _)| i)
}

// ---------- Semantic scroll landing ----------

#[derive(Debug, Clone)]
pub struct ScrollLanding {
    pub landing_line: usize,
    pub chosen_sequence: Option<(usize, usize)>, // (start_line, end_line)
    /// Exponential decay rate solved backward from the endpoint so the
    /// fling feels like physics and lands like intent.
    pub decay_per_sec: f64,
    pub duration_sec: f64,
    pub overshoot_lines: f64,
}

/// Choose a scroll endpoint: end (down) or start (up) of a discovered
/// sequence spanning more than 3 screen heights, nearest to where pure
/// physics would have died. Falls back to the physics endpoint.
pub fn semantic_scroll_landing(
    sequences: &[Sequence],
    current_line: usize,
    velocity_lines_per_sec: f64,
    viewport_lines: usize,
    total_lines: usize,
) -> ScrollLanding {
    let friction = 2.2; // 1/sec exponential decay, typical fling feel
    let physics_travel = velocity_lines_per_sec / friction;
    let physics_end = (current_line as f64 + physics_travel)
        .clamp(0.0, total_lines.saturating_sub(1) as f64);
    let min_span = viewport_lines.saturating_mul(3);
    let down = velocity_lines_per_sec >= 0.0;
    let mut best: Option<&Sequence> = None;
    let mut best_dist = f64::MAX;
    for s in sequences {
        if s.end_line.saturating_sub(s.start_line) < min_span {
            continue;
        }
        let target = if down { s.end_line } else { s.start_line } as f64;
        if down && target <= current_line as f64 {
            continue;
        }
        if !down && target >= current_line as f64 {
            continue;
        }
        let dist = (target - physics_end).abs();
        if dist < best_dist {
            best_dist = dist;
            best = Some(s);
        }
    }
    let (landing, chosen) = match best {
        Some(s) => (
            if down { s.end_line } else { s.start_line },
            Some((s.start_line, s.end_line)),
        ),
        None => (physics_end.round() as usize, None),
    };
    // Solve decay backward: travel = v / decay  =>  decay = v / travel.
    let travel = (landing as f64 - current_line as f64).abs().max(1.0);
    let decay = (velocity_lines_per_sec.abs() / travel).clamp(0.4, 8.0);
    ScrollLanding {
        landing_line: landing.min(total_lines.saturating_sub(1)),
        chosen_sequence: chosen,
        decay_per_sec: decay,
        duration_sec: (20.0f64).ln() / decay, // to 5% velocity
        overshoot_lines: (travel * 0.02).min(3.0),
    }
}

// ---------- Silhouette streaming preview ----------

#[derive(Debug, Clone)]
pub struct SilhouetteLine {
    pub line: usize,
    pub length: usize,
    pub indent: usize,
    pub class: &'static str, // statistical class, not syntax
    pub cluster: usize,
    pub resolved: bool,
}

/// Line-shape skeleton for not-yet-loaded regions: length, indent,
/// statistical class (entropy band), embedding cluster. Viewport-near
/// lines resolve first (progressive sharpening order returned).
pub fn silhouette(text: &str, viewport_line: usize) -> (Vec<SilhouetteLine>, Vec<usize>) {
    let embeddings = window_embeddings(text, 16, None);
    let clusters = cluster(&embeddings, 0.55);
    let lines: Vec<SilhouetteLine> = text
        .lines()
        .enumerate()
        .map(|(i, l)| {
            let e = entropy(l);
            SilhouetteLine {
                line: i,
                length: l.chars().count(),
                indent: l.len() - l.trim_start().len(),
                class: if l.trim().is_empty() {
                    "blank"
                } else if e < 2.5 {
                    "repetitive"
                } else if e > 4.5 {
                    "dense"
                } else {
                    "body"
                },
                cluster: clusters.get(i / 16).copied().unwrap_or(0),
                resolved: false,
            }
        })
        .collect();
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by_key(|i| (*i as i64 - viewport_line as i64).abs());
    (lines, order)
}

// ---------- Palette surfaces (both surfaces via open_ai_lines) ----------

fn zero_state(what: &str) -> Vec<String> {
    vec![
        format!("No buffer content to decipher yet ({what})."),
        "Open a file; the decipher runs on the live buffer, all data treated the same.".into(),
    ]
}

pub fn decipher_lines(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return zero_state("structure");
    }
    let d = decipher(text);
    let mut out = vec![
        format!(
            "Deciphered {} lines / {} chars — no file-type logic, structure from the data itself",
            d.lines, d.chars
        ),
        format!(
            "Sparse tensor T[position,symbol,scale]: {} nonzeros, density {:.5}, dominant sigma {:.2}",
            d.tensor_nnz, d.tensor_density, d.dominant_sigma
        ),
    ];
    if d.delimiters.is_empty() {
        out.push("Delimiters: none discovered statistically".into());
    } else {
        for p in &d.delimiters {
            out.push(format!(
                "Delimiter '{}'..'{}' balance {:.2} max-depth {} spans {}",
                p.open, p.close, p.balance_ratio, p.max_depth, p.spans
            ));
        }
    }
    match d.repetition {
        Some((lag, corr)) => out.push(format!(
            "Repetition period: {lag} lines (autocorrelation {corr:.2})"
        )),
        None => out.push("Repetition period: none above threshold".into()),
    }
    out.push(format!(
        "Entropy change-points: {}",
        if d.change_points.is_empty() {
            "none".into()
        } else {
            d.change_points.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(", ")
        }
    ));
    let emb = window_embeddings(text, 16, None);
    let sem = semantic_change_points(&emb, 0.35);
    out.push(format!(
        "Semantic change-points (hashed-embedding fallback, lexical): {}",
        if sem.is_empty() {
            "none".into()
        } else {
            sem.iter().map(|c| (c * 16).to_string()).collect::<Vec<_>>().join(", ")
        }
    ));
    out
}

pub fn sequence_lines(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return zero_state("sequences");
    }
    let d = decipher(text);
    if d.sequences.is_empty() {
        return vec!["No sequences discovered above importance threshold.".into()];
    }
    d.sequences
        .iter()
        .take(60)
        .map(|s| {
            format!(
                "lines {}-{} [{}] {} words, chars {}-{}, MDL importance {:.4}",
                s.start_line + 1,
                s.end_line + 1,
                s.kind,
                s.words,
                s.start_char,
                s.end_char,
                s.importance
            )
        })
        .collect()
}

pub fn anomaly_lines(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return zero_state("anomalies");
    }
    let emb = window_embeddings(text, 16, None);
    let scores = anomaly_scores(&emb);
    let mut ranked: Vec<(usize, f32)> = scores.into_iter().enumerate().collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut out = vec![
        "Anomaly windows (hashed-embedding fallback, lexical — model vectors upgrade this):".into(),
    ];
    for (w, score) in ranked.iter().take(20) {
        out.push(format!(
            "lines {}-{} anomaly {:.3}",
            w * 16 + 1,
            w * 16 + 16,
            score
        ));
    }
    out
}

pub fn scroll_landing_lines(text: &str, current_line: usize, viewport_lines: usize) -> Vec<String> {
    if text.trim().is_empty() {
        return zero_state("scroll landing");
    }
    let d = decipher(text);
    let mut out = vec![format!(
        "Semantic scroll landing from line {} (viewport {} lines, sequences > {} lines qualify):",
        current_line + 1,
        viewport_lines,
        viewport_lines * 3
    )];
    for (label, velocity) in [
        ("gentle fling down", 60.0),
        ("hard fling down", 240.0),
        ("hard fling up", -240.0),
    ] {
        let l = semantic_scroll_landing(&d.sequences, current_line, velocity, viewport_lines, d.lines);
        out.push(format!(
            "{label}: lands line {} decay {:.2}/s duration {:.2}s overshoot {:.1} lines{}",
            l.landing_line + 1,
            l.decay_per_sec,
            l.duration_sec,
            l.overshoot_lines,
            match l.chosen_sequence {
                Some((a, b)) => format!(" (sequence lines {}-{})", a + 1, b + 1),
                None => " (physics endpoint, no qualifying sequence)".into(),
            }
        ));
    }
    out
}

pub fn silhouette_lines(text: &str, viewport_line: usize) -> Vec<String> {
    if text.trim().is_empty() {
        return zero_state("silhouette");
    }
    let (lines, order) = silhouette(text, viewport_line);
    let mut out = vec![format!(
        "Silhouette: {} lines, resolve order starts at viewport line {} (nearest first)",
        lines.len(),
        viewport_line + 1
    )];
    for l in lines.iter().take(60) {
        let bar: String = " ".repeat(l.indent.min(24))
            + &"#".repeat((l.length / 4).clamp(0, 60));
        out.push(format!(
            "{:>5} [{:<10} c{}] {}",
            l.line + 1,
            l.class,
            l.cluster,
            bar
        ));
    }
    out.push(format!(
        "Progressive resolution order (first 20): {}",
        order.iter().take(20).map(|i| (i + 1).to_string()).collect::<Vec<_>>().join(", ")
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tensor_stores_nonzeros_only_and_contracts() {
        let mut t = SparseTensor::new([2, 3, 2]);
        t.push([0, 1, 0], 2.0);
        t.push([1, 1, 1], 3.0);
        t.push([0, 0, 0], 0.0);
        assert_eq!(t.nnz(), 2);
        assert_eq!(t.contract_mode(1), vec![0.0, 5.0, 0.0]);
    }

    #[test]
    fn topk_similarity_finds_shared_symbols() {
        let rows = vec![vec![(1, 1.0)], vec![(1, 1.0)], vec![(2, 1.0)]];
        let sims = topk_sparse_similarity(&rows, 2);
        assert_eq!(sims[0][0].0, 1);
        assert!(sims[2].is_empty());
    }

    #[test]
    fn power_iteration_recovers_dominant_structure() {
        let rows = vec![vec![(0, 3.0)], vec![(0, 3.0)], vec![(1, 0.1)]];
        let (u, _v, sigma) = power_iteration_rank1(&rows, 2, 32);
        assert!(sigma > 4.0);
        assert!(u[0] > u[2]);
    }

    #[test]
    fn delimiters_discovered_without_file_type() {
        let text = "a{b{c}d}e f{g}h i{j{k}l}m";
        let pairs = discover_delimiters(text);
        assert!(pairs.iter().any(|p| p.open == '{' && p.close == '}'));
    }

    #[test]
    fn sequences_extracted_with_spans() {
        let text = "x { hello world } y { again here } z { third one }";
        let pairs = discover_delimiters(text);
        let seqs = delimiter_sequences(text, &pairs);
        assert!(seqs.len() >= 3);
        assert!(seqs.iter().all(|s| s.words >= 2));
    }

    #[test]
    fn entropy_and_change_points() {
        assert!(entropy("aaaaaaaa") < entropy("abcdefgh"));
        let mut text = "aaaa bbbb cccc\n".repeat(12);
        text += &"x9!q z2#w p7$k m4@v\n".repeat(12);
        assert!(!entropy_change_points(&text, 8, 0.2).is_empty());
    }

    #[test]
    fn repetition_period_found() {
        let mut text = String::new();
        for i in 0..40 {
            text += if i % 4 == 0 { "header line here\n" } else { "x\n" };
        }
        let (lag, corr) = repetition_period(&text, 16).expect("period");
        assert_eq!(lag, 4);
        assert!(corr > 0.3);
    }

    #[test]
    fn embeddings_anomaly_and_intent() {
        let emb = vec![
            hashed_embedding("retry backoff timeout retry backoff"),
            hashed_embedding("retry backoff timeout retry backoff"),
            hashed_embedding("zebra quantum xylophone jazz"),
        ];
        let scores = anomaly_scores(&emb);
        assert!(scores[2] > scores[0]);
        let intent = hashed_embedding("retry backoff timeout");
        assert_eq!(intent_match(&emb, &intent, 0), Some(1));
    }

    #[test]
    fn scroll_landing_chooses_big_sequence_end() {
        let seq = Sequence {
            start_char: 0,
            end_char: 0,
            start_line: 10,
            end_line: 200,
            words: 0,
            kind: "delimiter",
            importance: 1.0,
        };
        let landing = semantic_scroll_landing(&[seq], 0, 240.0, 40, 1000);
        assert_eq!(landing.landing_line, 200);
        assert_eq!(landing.chosen_sequence, Some((10, 200)));
        assert!(landing.decay_per_sec > 0.0);
    }

    #[test]
    fn silhouette_orders_by_viewport_distance() {
        let text = (0..50).map(|i| format!("line {i} content")).collect::<Vec<_>>().join("\n");
        let (lines, order) = silhouette(&text, 25);
        assert_eq!(lines.len(), 50);
        assert_eq!(order[0], 25);
    }

    #[test]
    fn decipher_end_to_end_and_zero_state() {
        let text = "fn a() { x(); }\nfn b() { y(); }\nfn c() { z(); }\n".repeat(10);
        let d = decipher(&text);
        assert!(d.tensor_nnz > 0);
        assert!(!decipher_lines(&text).is_empty());
        assert!(decipher_lines("").iter().any(|l| l.contains("No buffer")));
    }
}
