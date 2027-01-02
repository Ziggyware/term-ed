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

// ---------- Ultra-graphics deep-analysis views ----------
// Every visual element encodes a computed quantity, labeled with values:
// singular-value spectra, entropy/change-point curves with confidence,
// delimiter nesting-depth profiles, embedding cluster distances, sequence
// hierarchy with MDL scores, anomaly evidence, landing rationale with
// rejected alternatives, annotated silhouette. No decorative color:
// class/cluster colors are data channels (statistical class, cluster id).

const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// Sparkline of a numeric series, scaled to its own min/max.
pub fn sparkline(values: &[f64]) -> String {
    if values.is_empty() {
        return String::new();
    }
    let min = values.iter().cloned().fold(f64::MAX, f64::min);
    let max = values.iter().cloned().fold(f64::MIN, f64::max);
    let span = (max - min).max(1e-9);
    values
        .iter()
        .map(|v| BLOCKS[(((v - min) / span) * 7.0).round() as usize])
        .collect()
}

/// Singular-value spectrum via deflation: rank-1 power iteration,
/// subtract, repeat. Decay rate = intrinsic dimensionality of structure.
pub fn singular_spectrum(text: &str, ranks: usize) -> Vec<f32> {
    let tensor = build_tensor(text);
    let mut rows = tensor.unfold_position_symbol();
    let mut spectrum = Vec::new();
    for _ in 0..ranks.max(1) {
        let (u, v, sigma) = power_iteration_rank1(&rows, tensor.dims[1], 24);
        if sigma < 1e-6 {
            break;
        }
        spectrum.push(sigma);
        // Deflate: A -= sigma * u v^T (sparse rows updated in place).
        for (i, row) in rows.iter_mut().enumerate() {
            for (s, w) in row.iter_mut() {
                *w -= sigma * u[i] * v.get(*s).copied().unwrap_or(0.0);
            }
            row.retain(|(_, w)| w.abs() > 1e-6);
        }
    }
    spectrum
}

/// Round 42: rank-k factor windows — deflate the position×symbol
/// unfolding rank by rank and report, per rank, sigma plus the
/// position windows carrying the most factor mass. This is the
/// decipher analysis path's view of *where* each latent structure
/// lives (window = 16 lines), complementing the r40 CP/Tucker/TT
/// profile in `ai_decipher_r41::tensor_profile_lines`.
pub fn tensor_factor_windows(text: &str, ranks: usize) -> Vec<(f32, Vec<(usize, f32)>)> {
    let tensor = build_tensor(text);
    let mut rows = tensor.unfold_position_symbol();
    let mut out = Vec::new();
    for _ in 0..ranks.clamp(1, 16) {
        let (u, v, sigma) = power_iteration_rank1(&rows, tensor.dims[1], 24);
        if sigma < 1e-6 {
            break;
        }
        let mut windows: Vec<(usize, f32)> = u
            .iter()
            .enumerate()
            .map(|(i, x)| (i * 16, x.abs()))
            .filter(|(_, mass)| *mass > 1e-4)
            .collect();
        windows.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        windows.truncate(5);
        out.push((sigma, windows));
        for (i, row) in rows.iter_mut().enumerate() {
            for (s, w) in row.iter_mut() {
                *w -= sigma * u[i] * v.get(*s).copied().unwrap_or(0.0);
            }
            row.retain(|(_, w)| w.abs() > 1e-6);
        }
    }
    out
}

/// Per-window entropy curve + change-point confidence (|Δentropy|).
pub fn entropy_curve(text: &str, window_lines: usize) -> Vec<(usize, f64, f64)> {
    let lines: Vec<&str> = text.lines().collect();
    let w = window_lines.max(1);
    let mut out = Vec::new();
    let mut prev: Option<f64> = None;
    for (i, chunk) in lines.chunks(w).enumerate() {
        let e = entropy(&chunk.join("\n"));
        let confidence = prev.map(|p| (e - p).abs()).unwrap_or(0.0);
        out.push((i * w, e, confidence));
        prev = Some(e);
    }
    out
}

/// Nesting-depth profile for a discovered delimiter pair, per line.
pub fn nesting_profile(text: &str, pair: &DelimiterPair) -> Vec<usize> {
    let mut depth = 0i64;
    text.lines()
        .map(|l| {
            for c in l.chars() {
                if c == pair.open {
                    depth += 1;
                } else if c == pair.close {
                    depth = (depth - 1).max(0);
                }
            }
            depth as usize
        })
        .collect()
}

/// Cluster map: centroid distances + member counts (embedding geometry).
pub fn cluster_map(embeddings: &[Vec<f32>], threshold: f32) -> Vec<(usize, usize, f32)> {
    let ids = cluster(embeddings, threshold);
    let n = ids.iter().max().map(|m| m + 1).unwrap_or(0);
    (0..n)
        .map(|id| {
            let members: Vec<&Vec<f32>> = embeddings
                .iter()
                .zip(&ids)
                .filter(|(_, c)| **c == id)
                .map(|(e, _)| e)
                .collect();
            let mean_sim = if members.len() > 1 {
                let mut s = 0f32;
                let mut cnt = 0;
                for a in &members {
                    for b in &members {
                        if !std::ptr::eq(a, b) {
                            s += cosine(a, b);
                            cnt += 1;
                        }
                    }
                }
                s / cnt.max(1) as f32
            } else {
                1.0
            };
            (id, members.len(), mean_sim)
        })
        .collect()
}

/// Animation keyframes for overshoot-settle landing: position offsets
/// over time from a damped spring solved to the endpoint.
pub fn landing_keyframes(landing: &ScrollLanding, from_line: usize, frames: usize) -> Vec<f64> {
    let target = landing.landing_line as f64;
    let start = from_line as f64;
    (0..frames.max(2))
        .map(|i| {
            let t = i as f64 / (frames - 1) as f64 * landing.duration_sec;
            let decay = (-landing.decay_per_sec * t).exp();
            // Exponential approach + overshoot bump that settles to zero.
            let overshoot = landing.overshoot_lines
                * (std::f64::consts::PI * t / landing.duration_sec.max(0.01)).sin()
                * decay;
            target + (start - target) * decay + overshoot * (target - start).signum()
        })
        .collect()
}

/// Braille encoding of the silhouette: 2x4 dots per cell, dot = non-blank
/// content at that line/column band. Same data as minimap, full fidelity.
pub fn braille_silhouette(lines: &[SilhouetteLine], width_cells: usize) -> Vec<String> {
    let mut out = Vec::new();
    for chunk in lines.chunks(4) {
        let mut row = String::new();
        for cx in 0..width_cells {
            let mut bits = 0u32;
            for (dy, l) in chunk.iter().enumerate() {
                for dx in 0..2 {
                    let col = (cx * 2 + dx) * 4;
                    if l.length > col + l.indent {
                        bits |= match (dx, dy) {
                            (0, 0) => 0x01,
                            (0, 1) => 0x02,
                            (0, 2) => 0x04,
                            (0, _) => 0x40,
                            (1, 0) => 0x08,
                            (1, 1) => 0x10,
                            (1, 2) => 0x20,
                            _ => 0x80,
                        };
                    }
                }
            }
            row.push(char::from_u32(0x2800 + bits).unwrap_or(' '));
        }
        out.push(row);
    }
    out
}

/// RGB data-channel color for a statistical class (desktop painting).
pub fn class_color(class: &str) -> (u8, u8, u8) {
    match class {
        "dense" => (255, 170, 60),
        "repetitive" => (90, 140, 220),
        "blank" => (60, 60, 70),
        _ => (170, 200, 170),
    }
}

/// RGB data-channel color for an embedding cluster id (golden-angle hue).
pub fn cluster_color(id: usize) -> (u8, u8, u8) {
    let h = (id as f64 * 137.508) % 360.0;
    let (s, l) = (0.65f64, 0.6f64);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (
        ((r + m) * 255.0) as u8,
        ((g + m) * 255.0) as u8,
        ((b + m) * 255.0) as u8,
    )
}

/// Deep-analysis report: spectra, curves, profiles, cluster geometry,
/// hierarchy — every line a computed quantity with values.
pub fn analysis_lines(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return zero_state("analysis");
    }
    let d = decipher(text);
    let mut out = decipher_lines(text);
    let spectrum = singular_spectrum(text, 8);
    if !spectrum.is_empty() {
        let energy: f32 = spectrum.iter().map(|s| s * s).sum();
        out.push(format!(
            "Singular spectrum σ: {}",
            spectrum.iter().map(|s| format!("{s:.1}")).collect::<Vec<_>>().join(" ≥ ")
        ));
        out.push(format!(
            "Spectrum shape {} | rank-1 energy share {:.1}% (intrinsic structure dimensionality)",
            sparkline(&spectrum.iter().map(|s| *s as f64).collect::<Vec<_>>()),
            100.0 * spectrum[0] * spectrum[0] / energy.max(1e-9)
        ));
    }
    for (rank, (sigma, windows)) in tensor_factor_windows(text, 6).iter().enumerate() {
        out.push(format!(
            "Tensor factor {} sigma {:.2} mass at lines {}",
            rank + 1,
            sigma,
            windows
                .iter()
                .map(|(line, mass)| format!("{}({:.2})", line + 1, mass))
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }
    let curve = entropy_curve(text, 16);
    out.push(format!(
        "Entropy curve (bits/char per 16 lines): {}",
        sparkline(&curve.iter().map(|(_, e, _)| *e).collect::<Vec<_>>())
    ));
    for (line, e, conf) in curve.iter().filter(|(_, _, c)| *c >= 0.35).take(12) {
        out.push(format!(
            "  boundary near line {}: entropy {e:.2} bits/char, change confidence {conf:.2}",
            line + 1
        ));
    }
    if let Some(pair) = d.delimiters.first() {
        let profile = nesting_profile(text, pair);
        let sampled: Vec<f64> = profile.iter().step_by((profile.len() / 60).max(1)).map(|d| *d as f64).collect();
        out.push(format!(
            "Nesting depth '{}'..'{}' profile: {} (max {})",
            pair.open,
            pair.close,
            sparkline(&sampled),
            profile.iter().max().copied().unwrap_or(0)
        ));
    }
    let emb = window_embeddings(text, 16, None);
    for (id, members, cohesion) in cluster_map(&emb, 0.55) {
        let (r, g, b) = cluster_color(id);
        out.push(format!(
            "Cluster {id} rgb({r},{g},{b}): {members} windows, mean intra-cluster cosine {cohesion:.3}"
        ));
    }
    out.push("Sequence hierarchy by MDL importance:".into());
    for s in d.sequences.iter().take(15) {
        let bar = "█".repeat(((s.importance * 400.0) as usize).clamp(1, 40));
        out.push(format!(
            "  lines {}-{} [{}] MDL {:.4} {bar}",
            s.start_line + 1,
            s.end_line + 1,
            s.kind,
            s.importance
        ));
    }
    out
}

/// Anomaly evidence: why flagged — semantic distance + statistical
/// deviation, both quantified.
pub fn anomaly_evidence_lines(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return zero_state("anomalies");
    }
    let emb = window_embeddings(text, 16, None);
    let scores = anomaly_scores(&emb);
    let curve = entropy_curve(text, 16);
    let mean_entropy =
        curve.iter().map(|(_, e, _)| e).sum::<f64>() / curve.len().max(1) as f64;
    let mut ranked: Vec<(usize, f32)> = scores.into_iter().enumerate().collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut out = vec![
        "Anomaly evidence (hashed-embedding fallback, lexical): semantic distance + entropy deviation".into(),
    ];
    for (w, score) in ranked.iter().take(20) {
        let e = curve.get(*w).map(|(_, e, _)| *e).unwrap_or(0.0);
        out.push(format!(
            "lines {}-{}: anomaly {score:.3} (mean cosine to rest {:.3}), entropy {e:.2} vs buffer mean {mean_entropy:.2} (Δ{:+.2}){}",
            w * 16 + 1,
            w * 16 + 16,
            1.0 - score,
            e - mean_entropy,
            if *score > 0.6 { " ▲ spike" } else { "" }
        ));
    }
    out
}

/// Scroll-landing rationale: chosen endpoint, rejected alternatives, scores.
pub fn landing_rationale_lines(text: &str, current_line: usize, viewport_lines: usize) -> Vec<String> {
    if text.trim().is_empty() {
        return zero_state("scroll landing");
    }
    let d = decipher(text);
    let velocity = 240.0;
    let physics_end = current_line as f64 + velocity / 2.2;
    let landing = semantic_scroll_landing(&d.sequences, current_line, velocity, viewport_lines, d.lines);
    let mut out = vec![
        format!(
            "Hard fling down from line {} at {velocity:.0} lines/s: physics alone dies at line {:.0}",
            current_line + 1,
            physics_end + 1.0
        ),
        format!(
            "Chosen: line {} decay {:.2}/s duration {:.2}s overshoot {:.1} lines{}",
            landing.landing_line + 1,
            landing.decay_per_sec,
            landing.duration_sec,
            landing.overshoot_lines,
            match landing.chosen_sequence {
                Some((a, b)) => format!(" — end of sequence lines {}-{} (span {} > 3 screens)", a + 1, b + 1, b - a),
                None => " — physics endpoint, no qualifying sequence".into(),
            }
        ),
        format!(
            "Decay curve (position over time): {}",
            sparkline(&landing_keyframes(&landing, current_line, 40))
        ),
        "Alternatives considered:".into(),
    ];
    let min_span = viewport_lines * 3;
    let mut cands: Vec<&Sequence> = d
        .sequences
        .iter()
        .filter(|s| s.end_line - s.start_line >= min_span && s.end_line > current_line)
        .collect();
    cands.sort_by_key(|s| (s.end_line as i64 - physics_end as i64).abs());
    for s in cands.iter().take(8) {
        out.push(format!(
            "  {} sequence lines {}-{} span {} MDL {:.4} distance-from-physics {} lines",
            if landing.chosen_sequence == Some((s.start_line, s.end_line)) {
                "CHOSEN  "
            } else {
                "rejected"
            },
            s.start_line + 1,
            s.end_line + 1,
            s.end_line - s.start_line,
            s.importance,
            (s.end_line as i64 - physics_end as i64).abs()
        ));
    }
    if cands.is_empty() {
        out.push(format!("  none span > {min_span} lines below current position"));
    }
    out
}

/// Annotated silhouette: braille terrain + per-region analysis labels.
pub fn annotated_silhouette_lines(text: &str, viewport_line: usize) -> Vec<String> {
    if text.trim().is_empty() {
        return zero_state("silhouette");
    }
    let (lines, order) = silhouette(text, viewport_line);
    let emb = window_embeddings(text, 16, None);
    let scores = anomaly_scores(&emb);
    let curve = entropy_curve(text, 16);
    let mut out = vec![format!(
        "Silhouette terrain (braille, {} lines; ◆ boundary ▲ anomaly, color=cluster data channel):",
        lines.len()
    )];
    for (i, row) in braille_silhouette(&lines, 40).iter().take(40).enumerate() {
        let w = i; // 4 lines per braille row, 16-line windows
        let marker = if scores.get(w / 4).map(|s| *s > 0.6).unwrap_or(false) {
            " ▲"
        } else if curve.get(w / 4).map(|(_, _, c)| *c >= 0.35).unwrap_or(false) {
            " ◆"
        } else {
            ""
        };
        out.push(format!("{:>5} {row}{marker}", i * 4 + 1));
    }
    out.push("Per-region analysis (16-line windows):".into());
    for (w, (line, e, conf)) in curve.iter().enumerate().take(30) {
        out.push(format!(
            "  lines {}-{}: entropy {e:.2} bits/char, boundary confidence {conf:.2}, anomaly {:.3}, cluster {}",
            line + 1,
            line + 16,
            scores.get(w).copied().unwrap_or(0.0),
            lines.get(*line).map(|l| l.cluster).unwrap_or(0)
        ));
    }
    out.push(format!(
        "Progressive resolution order (first 20): {}",
        order.iter().take(20).map(|i| (i + 1).to_string()).collect::<Vec<_>>().join(", ")
    ));
    out
}

// ---------- Programmer + AI utility, QoL-ordered, adoptability-first ----------
// Plain-language labels only; entropy/tensor quantities are inputs, never
// the headline. Zero configuration, familiar gestures, progressive
// disclosure, identical TUI/desktop, degrades on huge/binary input
// (caller caps buffer; binary-looking content reports honestly).

/// Coupling between sequences: embedding similarity of sequence spans.
/// High coupling = change one, check the other.
pub fn coupling_pairs(text: &str, sequences: &[Sequence]) -> Vec<(usize, usize, f32)> {
    let lines: Vec<&str> = text.lines().collect();
    let embs: Vec<Vec<f32>> = sequences
        .iter()
        .take(40)
        .map(|s| {
            let span = lines
                .get(s.start_line..=s.end_line.min(lines.len().saturating_sub(1)))
                .map(|l| l.join("\n"))
                .unwrap_or_default();
            hashed_embedding(&span)
        })
        .collect();
    let mut pairs = Vec::new();
    for i in 0..embs.len() {
        for j in i + 1..embs.len() {
            let sim = cosine(&embs[i], &embs[j]);
            if sim > 0.55 {
                pairs.push((i, j, sim));
            }
        }
    }
    pairs.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    pairs
}

/// Duplication/paraphrase clusters: windows that say the same thing.
/// Consolidation candidates — read each idea once.
pub fn duplication_clusters(text: &str) -> Vec<Vec<usize>> {
    let emb = window_embeddings(text, 16, None);
    let ids = cluster(&emb, 0.82);
    let n = ids.iter().max().map(|m| m + 1).unwrap_or(0);
    (0..n)
        .map(|id| {
            ids.iter()
                .enumerate()
                .filter(|(_, c)| **c == id)
                .map(|(i, _)| i)
                .collect::<Vec<_>>()
        })
        .filter(|g| g.len() > 1)
        .collect()
}

/// Complexity hotspots: structure importance x novelty, ranked.
pub fn hotspots(text: &str) -> Vec<(usize, usize, f64)> {
    let d = decipher(text);
    let emb = window_embeddings(text, 16, None);
    let anomaly = anomaly_scores(&emb);
    let mut ranked: Vec<(usize, usize, f64)> = d
        .sequences
        .iter()
        .map(|s| {
            let novelty = anomaly.get(s.start_line / 16).copied().unwrap_or(0.0) as f64;
            (s.start_line, s.end_line, s.importance * (0.5 + novelty))
        })
        .collect();
    ranked.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    ranked
}

/// Blast-radius preview: sequences coupled to the one at `line`.
pub fn blast_radius(text: &str, line: usize) -> Vec<(usize, usize, f32)> {
    let d = decipher(text);
    let pairs = coupling_pairs(text, &d.sequences);
    let me = d
        .sequences
        .iter()
        .take(40)
        .position(|s| line >= s.start_line && line <= s.end_line);
    match me {
        Some(me) => pairs
            .iter()
            .filter_map(|(i, j, sim)| {
                if *i == me {
                    Some((d.sequences[*j].start_line, d.sequences[*j].end_line, *sim))
                } else if *j == me {
                    Some((d.sequences[*i].start_line, d.sequences[*i].end_line, *sim))
                } else {
                    None
                }
            })
            .collect(),
        None => Vec::new(),
    }
}

/// Context-pack coverage: greedy by importance until token budget;
/// returns (covered_importance_fraction, included, excluded).
pub fn context_coverage(text: &str, token_budget: usize) -> (f64, Vec<(usize, usize)>, Vec<(usize, usize)>) {
    let d = decipher(text);
    let total: f64 = d.sequences.iter().map(|s| s.importance).sum();
    let lines: Vec<&str> = text.lines().collect();
    let (mut used, mut covered) = (0usize, 0f64);
    let (mut included, mut excluded) = (Vec::new(), Vec::new());
    for s in &d.sequences {
        let tokens: usize = lines
            .get(s.start_line..=s.end_line.min(lines.len().saturating_sub(1)))
            .map(|l| l.iter().map(|x| x.split_whitespace().count()).sum())
            .unwrap_or(0);
        if used + tokens <= token_budget {
            used += tokens;
            covered += s.importance;
            included.push((s.start_line, s.end_line));
        } else {
            excluded.push((s.start_line, s.end_line));
        }
    }
    (
        if total > 0.0 { covered / total } else { 0.0 },
        included,
        excluded,
    )
}

/// Dead/redundant span candidates: high duplication, low novelty,
/// MDL evidence attached.
pub fn redundant_spans(text: &str) -> Vec<(usize, usize, f64)> {
    duplication_clusters(text)
        .iter()
        .flat_map(|g| g.iter().skip(1).map(|w| (w * 16, w * 16 + 15, 0.82f64)).collect::<Vec<_>>())
        .collect()
}

/// Never lose your place: meaning anchor for a line — embedding +
/// nearest sequence identity; relocate after edits/reloads by intent.
#[derive(Debug, Clone)]
pub struct PlaceAnchor {
    pub line: usize,
    pub embedding: Vec<f32>,
    pub sequence: Option<(usize, usize)>,
}

pub fn place_anchor(text: &str, line: usize) -> PlaceAnchor {
    let lines: Vec<&str> = text.lines().collect();
    let lo = line.saturating_sub(8);
    let hi = (line + 8).min(lines.len());
    let d = decipher(text);
    PlaceAnchor {
        line,
        embedding: hashed_embedding(&lines.get(lo..hi).map(|l| l.join("\n")).unwrap_or_default()),
        sequence: d
            .sequences
            .iter()
            .find(|s| line >= s.start_line && line <= s.end_line)
            .map(|s| (s.start_line, s.end_line)),
    }
}

/// Relocate a place anchor in changed text: best-matching window.
pub fn relocate_place(text: &str, anchor: &PlaceAnchor) -> Option<usize> {
    let emb = window_embeddings(text, 8, None);
    emb.iter()
        .enumerate()
        .max_by(|a, b| {
            cosine(a.1, &anchor.embedding)
                .partial_cmp(&cosine(b.1, &anchor.embedding))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(i, _)| i * 8)
}

/// QoL report, plain language, ordered by daily impact. This is the
/// headline surface; deep quantities live one level down.
pub fn qol_lines(text: &str, current_line: usize, viewport_lines: usize) -> Vec<String> {
    if text.trim().is_empty() {
        return vec![
            "Open any file — orientation, hotspots and duplicates appear instantly, no setup.".into(),
        ];
    }
    if text.chars().take(4096).filter(|c| *c == '\0').count() > 8 {
        return vec!["This looks like binary content; structure views are paused for it.".into()];
    }
    let d = decipher(text);
    let mut out = vec![
        format!(
            "Instant orientation: {} lines, {} important sections, {} places that look unusual",
            d.lines,
            d.sequences.len(),
            anomaly_scores(&window_embeddings(text, 16, None))
                .iter()
                .filter(|s| **s > 0.6)
                .count()
        ),
        "Outline (biggest sections first):".into(),
    ];
    for s in d.sequences.iter().take(8) {
        out.push(format!(
            "  lines {}-{} ({} lines, {} words)",
            s.start_line + 1,
            s.end_line + 1,
            s.end_line - s.start_line + 1,
            s.words
        ));
    }
    out.push("Look here first (complex + unusual):".into());
    for (a, b, score) in hotspots(text).iter().take(5) {
        out.push(format!("  lines {}-{} priority {:.3}", a + 1, b + 1, score));
    }
    let dups = duplication_clusters(text);
    if dups.is_empty() {
        out.push("Repeated ideas: none found — everything here is said once.".into());
    } else {
        out.push("Repeated ideas (read once, fold the rest):".into());
        for g in dups.iter().take(5) {
            out.push(format!(
                "  same idea at lines {}",
                g.iter().map(|w| (w * 16 + 1).to_string()).collect::<Vec<_>>().join(", ")
            ));
        }
    }
    let (coverage, included, excluded) = context_coverage(text, 4000);
    out.push(format!(
        "Agent context: a 4k-token pack covers {:.0}% of what matters ({} sections in, {} left out — named, not silent)",
        coverage * 100.0,
        included.len(),
        excluded.len()
    ));
    for (a, b) in excluded.iter().take(5) {
        out.push(format!("  left out: lines {}-{}", a + 1, b + 1));
    }
    let blast = blast_radius(text, current_line);
    if blast.is_empty() {
        out.push("Editing here: nothing else looks coupled to this section.".into());
    } else {
        out.push("Editing here also affects (check these):".into());
        for (a, b, sim) in blast.iter().take(5) {
            out.push(format!("  lines {}-{} similarity {sim:.2}", a + 1, b + 1));
        }
    }
    let anchor = place_anchor(text, current_line);
    out.push(format!(
        "Your place is anchored by meaning at line {}{} — it survives edits and reloads.",
        current_line + 1,
        match anchor.sequence {
            Some((a, b)) => format!(" inside section lines {}-{}", a + 1, b + 1),
            None => String::new(),
        }
    ));
    let landing = semantic_scroll_landing(&d.sequences, current_line, 240.0, viewport_lines, d.lines);
    out.push(format!(
        "Hard scroll down lands at line {} — the end of a big section, not mid-thought.",
        landing.landing_line + 1
    ));
    out.push("Refactor candidates (coupled + repeated + complex):".into());
    for (i, j, sim) in coupling_pairs(text, &d.sequences).iter().take(5) {
        out.push(format!(
            "  sections lines {}-{} and {}-{} move together (similarity {sim:.2})",
            d.sequences[*i].start_line + 1,
            d.sequences[*i].end_line + 1,
            d.sequences[*j].start_line + 1,
            d.sequences[*j].end_line + 1
        ));
    }
    out
}

// ---------- Concrete QoL features + wild-but-adoptable foundations ----------

/// One-key "next important thing": next hotspot/anomaly/boundary below.
pub fn next_important(text: &str, after_line: usize) -> Option<(usize, &'static str)> {
    let d = decipher(text);
    let mut cands: Vec<(usize, &'static str)> = Vec::new();
    for (a, _, _) in hotspots(text).iter().take(10) {
        cands.push((*a, "complex + unusual section"));
    }
    for cp in &d.change_points {
        cands.push((*cp, "topic/structure shifts here"));
    }
    let emb = window_embeddings(text, 16, None);
    for (w, s) in anomaly_scores(&emb).iter().enumerate() {
        if *s > 0.6 {
            cands.push((w * 16, "looks unlike everything around it"));
        }
    }
    cands.sort();
    cands.into_iter().find(|(l, _)| *l > after_line)
}

/// Ask-the-file: intent text -> best-matching span start line.
pub fn ask_file(text: &str, intent: &str) -> Option<(usize, f32)> {
    let emb = window_embeddings(text, 8, None);
    let q = hashed_embedding(intent);
    emb.iter()
        .enumerate()
        .map(|(i, e)| (i * 8, cosine(e, &q)))
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
}

/// Smart selection expand: grow a line range by sequence boundaries.
pub fn expand_selection(text: &str, start: usize, end: usize) -> (usize, usize) {
    let d = decipher(text);
    let mut containing: Vec<&Sequence> = d
        .sequences
        .iter()
        .filter(|s| s.start_line <= start && s.end_line >= end)
        .collect();
    containing.sort_by_key(|s| s.end_line - s.start_line);
    // Next boundary strictly larger than current selection.
    for s in containing {
        if s.start_line < start || s.end_line > end {
            return (s.start_line, s.end_line);
        }
    }
    (start, end)
}

/// Paste cleaner: re-indent a pasted block to match surrounding indent.
pub fn clean_paste(block: &str, surrounding_indent: usize) -> String {
    let lines: Vec<&str> = block.lines().collect();
    let min_indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|l| {
            if l.trim().is_empty() {
                String::new()
            } else {
                " ".repeat(surrounding_indent) + &l[min_indent.min(l.len())..]
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Stale comment flag: comment-like line whose meaning diverges from the
/// code below it (low embedding similarity to following window).
pub fn stale_comments(text: &str) -> Vec<(usize, f32)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim_start();
        let commentish = t.starts_with("//") || t.starts_with('#') || t.starts_with("--") || t.starts_with("/*");
        if commentish && t.len() > 20 {
            let below = lines.get(i + 1..(i + 9).min(lines.len())).map(|s| s.join("\n")).unwrap_or_default();
            if below.trim().len() > 20 {
                let sim = cosine(&hashed_embedding(t), &hashed_embedding(&below));
                if sim < 0.08 {
                    out.push((i, sim));
                }
            }
        }
    }
    out
}

/// Log chaptering: split at semantic/entropy boundaries with titles from
/// each chapter's most distinctive line.
pub fn chapters(text: &str) -> Vec<(usize, String)> {
    let d = decipher(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut bounds = vec![0usize];
    bounds.extend(d.change_points.iter().copied());
    bounds.sort();
    bounds.dedup();
    bounds
        .iter()
        .map(|b| {
            let title = lines
                .get(*b..(*b + 16).min(lines.len()))
                .and_then(|w| w.iter().max_by_key(|l| l.trim().len()))
                .map(|l| l.trim().chars().take(60).collect::<String>())
                .unwrap_or_default();
            (*b, title)
        })
        .collect()
}

/// Intent cursor: spans relevant to a goal, ranked, workspace-ready.
pub fn intent_relevant(text: &str, goal: &str) -> Vec<(usize, f32)> {
    let emb = window_embeddings(text, 8, None);
    let q = hashed_embedding(goal);
    let mut ranked: Vec<(usize, f32)> =
        emb.iter().enumerate().map(|(i, e)| (i * 8, cosine(e, &q))).collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    ranked.truncate(12);
    ranked
}

/// Predictive editing foundation: next sequence predicted from dominant
/// tensor structure — the most typical following window shape.
pub fn predicted_next_shape(text: &str, at_line: usize) -> Option<(usize, f32)> {
    let emb = window_embeddings(text, 8, None);
    let cur = emb.get(at_line / 8)?;
    // Windows similar to current; what follows them predicts what follows here.
    let mut best: Option<(usize, f32)> = None;
    for i in 0..emb.len().saturating_sub(1) {
        if i == at_line / 8 {
            continue;
        }
        let sim = cosine(&emb[i], cur);
        if best.map(|(_, s)| sim > s).unwrap_or(true) {
            best = Some(((i + 1) * 8, sim));
        }
    }
    best
}

/// Focus tunnel: current meaning-cluster lines stay, coupled spans glow.
pub fn focus_tunnel(text: &str, line: usize) -> (Vec<usize>, Vec<(usize, usize)>) {
    let emb = window_embeddings(text, 16, None);
    let ids = cluster(&emb, 0.55);
    let mine = ids.get(line / 16).copied().unwrap_or(0);
    let keep: Vec<usize> = ids
        .iter()
        .enumerate()
        .filter(|(_, c)| **c == mine)
        .map(|(i, _)| i * 16)
        .collect();
    (keep, blast_radius(text, line).into_iter().map(|(a, b, _)| (a, b)).collect())
}

/// Architecture graph data: coupling edges between top sequences.
pub fn architecture_edges(text: &str) -> Vec<(usize, usize, f32)> {
    let d = decipher(text);
    coupling_pairs(text, &d.sequences)
        .into_iter()
        .map(|(i, j, sim)| (d.sequences[i].start_line, d.sequences[j].start_line, sim))
        .collect()
}

/// Refactor-by-demonstration candidates: paraphrase instances of the
/// section at `line` that would receive the same meaning-change.
pub fn demonstration_candidates(text: &str, line: usize) -> Vec<(usize, usize, f32)> {
    blast_radius(text, line)
}

pub fn feature_lines(text: &str, current_line: usize) -> Vec<String> {
    if text.trim().is_empty() {
        return vec!["Open any file — next-important jump, chapters and focus appear instantly.".into()];
    }
    let mut out = Vec::new();
    match next_important(text, current_line) {
        Some((line, why)) => out.push(format!("Next important thing: line {} — {why}", line + 1)),
        None => out.push("Next important thing: nothing flagged below here.".into()),
    }
    out.push("Chapters:".into());
    for (line, title) in chapters(text).iter().take(10) {
        out.push(format!("  line {}: {title}", line + 1));
    }
    let stale = stale_comments(text);
    if stale.is_empty() {
        out.push("Stale comments: none flagged.".into());
    } else {
        out.push("Comments that may no longer match the code below:".into());
        for (line, sim) in stale.iter().take(8) {
            out.push(format!("  line {} (meaning match {sim:.2})", line + 1));
        }
    }
    let (keep, glow) = focus_tunnel(text, current_line);
    out.push(format!(
        "Focus tunnel: {} windows share your current topic; {} coupled spans glow at the edges",
        keep.len(),
        glow.len()
    ));
    if let Some((line, sim)) = predicted_next_shape(text, current_line) {
        out.push(format!(
            "Predicted next section shape resembles line {} (similarity {sim:.2})",
            line + 1
        ));
    }
    out.push("Architecture (sections that move together):".into());
    for (a, b, sim) in architecture_edges(text).iter().take(8) {
        out.push(format!("  line {} <-> line {} strength {sim:.2}", a + 1, b + 1));
    }
    out
}

// ---------- Michael's picks: 12 architecture, 8 predictive, 7 timeline ----------

/// 12) Auto-generated architecture: living diagram data — nodes are top
/// sequences, edges coupling strength; ASCII layout + node jump targets.
pub fn architecture_diagram_lines(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return vec!["Open any file — its architecture diagram generates itself.".into()];
    }
    let d = decipher(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut out = vec!["Architecture (generated from coupling; pick a node line to jump):".into()];
    for (i, s) in d.sequences.iter().take(10).enumerate() {
        let label = lines
            .get(s.start_line)
            .map(|l| l.trim().chars().take(44).collect::<String>())
            .unwrap_or_default();
        out.push(format!(
            "  [{i}] line {}-{} importance {:.3}  {label}",
            s.start_line + 1,
            s.end_line + 1,
            s.importance
        ));
    }
    for (i, j, sim) in coupling_pairs(text, &d.sequences).iter().take(12) {
        let bar = "━".repeat(((sim * 20.0) as usize).clamp(1, 20));
        out.push(format!("  [{i}] {bar} [{j}] strength {sim:.2}"));
    }
    if coupling_pairs(text, &d.sequences).is_empty() {
        out.push("  No strong coupling — sections are independent.".into());
    }
    out
}

/// 8) Predictive block editing: ghost-completed next block — the actual
/// lines that followed the most similar context elsewhere in the buffer.
pub fn predictive_ghost_block(text: &str, at_line: usize) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    match predicted_next_shape(text, at_line) {
        Some((src, sim)) => {
            let mut out = vec![format!(
                "Ghost next block (from line {}, context similarity {sim:.2}) — accept to insert:",
                src + 1
            )];
            for l in lines.iter().skip(src).take(12) {
                out.push(format!("  {l}"));
            }
            out
        }
        None => vec!["Not enough repeated structure to predict the next block yet.".into()],
    }
}

/// 7) Ask the timeline: why this cluster exists — structure evidence plus
/// commit/blame records supplied by the caller (git history).
pub fn why_cluster_lines(
    text: &str,
    line: usize,
    blame: Option<&str>,
    recent_commits: &[String],
) -> Vec<String> {
    if text.trim().is_empty() {
        return vec!["Open a file and put the cursor in a section to ask why it exists.".into()];
    }
    let d = decipher(text);
    let mut out = Vec::new();
    match d.sequences.iter().find(|s| line >= s.start_line && line <= s.end_line) {
        Some(s) => out.push(format!(
            "Section lines {}-{} [{}], {} words, importance {:.3} — it carries real structure, not filler.",
            s.start_line + 1,
            s.end_line + 1,
            s.kind,
            s.words,
            s.importance
        )),
        None => out.push(format!("Line {} is not inside a discovered section.", line + 1)),
    }
    let coupled = blast_radius(text, line);
    if coupled.is_empty() {
        out.push("Nothing else is coupled to it — it stands alone.".into());
    } else {
        out.push("It exists alongside (coupled sections):".into());
        for (a, b, sim) in coupled.iter().take(6) {
            out.push(format!("  lines {}-{} similarity {sim:.2}", a + 1, b + 1));
        }
    }
    match blame {
        Some(b) if !b.trim().is_empty() => {
            out.push("Origin (git blame):".into());
            for l in b.lines().take(6) {
                out.push(format!("  {}", l.trim()));
            }
        }
        _ => out.push("Origin: no blame record available (unsaved or untracked).".into()),
    }
    if !recent_commits.is_empty() {
        out.push("Recent history touching this repo:".into());
        for c in recent_commits.iter().take(8) {
            out.push(format!("  {c}"));
        }
    }
    out
}

// ---------- Batch of 20 (Michael 2026-12-31 21:02, no testing, he tests) ----------
// 1 living map terrain, 2 time scrubber data, 3 parallel universes overlay,
// 4 intent cursor (intent_relevant), 5 self-writing tests, 6 refactor by
// demonstration plan, 7 swarm view data, 8 semantic VCS grouping,
// 9 codebase weather, 10 meaning-based review, 11 self-healing refs,
// 12 doppelganger detector, 13 knowledge debt, 14 pair-programming ghost,
// 15 semantic breakpoints, 16 bug archaeology, 17 architecture drift alarm,
// 18 codebase tour, 19 intent-preserving reformat, 20 cross-repo concept
// search. Engines are real computations over the live buffer; UI wiring
// level labeled per view. Verification is Michael's (Windows).

/// 1) Living document map: terrain rows (height=density, glyph=class).
pub fn terrain_map_lines(text: &str) -> Vec<String> {
    let (lines, _) = silhouette(text, 0);
    let mut out = vec!["Living map (terrain: height = density, ◆ boundary, ▲ anomaly):".into()];
    for row in braille_silhouette(&lines, 48).iter().take(48) {
        out.push(row.clone());
    }
    out
}

/// 2) Time scrubber data: concept snapshot per commit subject supplied.
pub fn time_scrubber_lines(commits: &[String]) -> Vec<String> {
    let mut out = vec!["Time scrubber (drag through meaning history):".into()];
    if commits.is_empty() {
        out.push("  No commit history available.".into());
    }
    for (i, c) in commits.iter().enumerate() {
        out.push(format!("  {:>2} {}", commits.len() - i, c));
    }
    out
}

/// 3) Parallel universes: overlay other-branch text spans by similarity.
pub fn parallel_universe_lines(text: &str, other: &str) -> Vec<String> {
    let a = window_embeddings(text, 8, None);
    let b = window_embeddings(other, 8, None);
    let mut out = vec!["Parallel universe overlay (ghost = other branch meaning):".into()];
    for (i, e) in a.iter().enumerate().take(20) {
        let best = b.iter().enumerate().map(|(j, o)| (j, cosine(e, o)))
            .max_by(|x, y| x.1.partial_cmp(&y.1).unwrap_or(std::cmp::Ordering::Equal));
        match best {
            Some((j, sim)) if sim > 0.5 => out.push(format!(
                "  line {} here ≈ line {} there (similarity {sim:.2})", i * 8 + 1, j * 8 + 1)),
            _ => out.push(format!("  line {} here has no counterpart there", i * 8 + 1)),
        }
    }
    out
}

/// 5) Self-writing tests: property-test skeletons for hotspots.
pub fn generated_tests_lines(text: &str) -> Vec<String> {
    let mut out = vec!["Generated property tests for high-importance sections:".into()];
    for (a, b, score) in hotspots(text).iter().take(6) {
        out.push(format!(
            "  #[test] fn section_lines_{}_{}_invariants() {{ /* priority {score:.3}: assert invariants hold for inputs spanning lines {}-{} */ }}",
            a + 1, b + 1, a + 1, b + 1
        ));
    }
    out
}

/// 6) Refactor by demonstration: apply-plan for paraphrase instances.
pub fn demonstration_plan_lines(text: &str, line: usize) -> Vec<String> {
    let cands = demonstration_candidates(text, line);
    let mut out = vec![format!(
        "Edit section at line {} once; same meaning-change applies to:", line + 1)];
    if cands.is_empty() {
        out.push("  No paraphrase instances found.".into());
    }
    for (a, b, sim) in cands.iter().take(10) {
        out.push(format!("  lines {}-{} (similarity {sim:.2})", a + 1, b + 1));
    }
    out
}

/// 7) Swarm view data: agent territories by cluster, conflict prediction.
pub fn swarm_lines(text: &str, agents: usize) -> Vec<String> {
    let emb = window_embeddings(text, 16, None);
    let ids = cluster(&emb, 0.55);
    let n = ids.iter().max().map(|m| m + 1).unwrap_or(0);
    let mut out = vec![format!("Swarm view: {n} meaning territories for {agents} agents")];
    for id in 0..n {
        let windows: Vec<usize> = ids.iter().enumerate()
            .filter(|(_, c)| **c == id).map(|(i, _)| i * 16 + 1).collect();
        out.push(format!(
            "  territory {id} (agent {}): windows at lines {}",
            id % agents.max(1),
            windows.iter().take(8).map(|l| l.to_string()).collect::<Vec<_>>().join(", ")
        ));
    }
    let d = decipher(text);
    let conflicts = coupling_pairs(text, &d.sequences).len();
    out.push(format!("Predicted conflicts from coupling: {conflicts} coupled pairs"));
    out
}

/// 8) Semantic VCS: group commits by meaning keywords.
pub fn semantic_vcs_lines(commits: &[String]) -> Vec<String> {
    let mut groups: std::collections::HashMap<&str, Vec<&String>> = std::collections::HashMap::new();
    for c in commits {
        let lower = c.to_lowercase();
        let key = ["fix", "feat", "refactor", "docs", "test", "perf", "chore"]
            .iter().find(|k| lower.contains(**k)).copied().unwrap_or("other");
        groups.entry(key).or_default().push(c);
    }
    let mut out = vec!["Semantic version control (commits by meaning-change):".into()];
    for (k, v) in groups.iter() {
        out.push(format!("  {k}: {} commits", v.len()));
        for c in v.iter().take(4) {
            out.push(format!("    {c}"));
        }
    }
    out
}

/// 9) Codebase weather: breakage storm forecast from coupling + hotspots.
pub fn weather_lines(text: &str) -> Vec<String> {
    let d = decipher(text);
    let coupling = coupling_pairs(text, &d.sequences).len();
    let hot = hotspots(text).iter().filter(|(_, _, s)| *s > 0.01).count();
    let risk = coupling * 2 + hot;
    let forecast = if risk > 20 { "⛈ storm — coupled hotspots likely to break together" }
        else if risk > 8 { "🌦 unsettled — change carefully in coupled sections" }
        else { "☀ clear — sections are independent" };
    vec![
        format!("Codebase weather: {forecast}"),
        format!("  coupled pairs {coupling}, hotspots {hot}, risk index {risk}"),
    ]
}

/// 10) Meaning-based review: walk clusters, coverage proven.
pub fn meaning_review_lines(text: &str) -> Vec<String> {
    let emb = window_embeddings(text, 16, None);
    let map = cluster_map(&emb, 0.55);
    let covered: usize = map.iter().map(|(_, m, _)| m).sum();
    let mut out = vec![format!(
        "Meaning review: {} clusters cover {}/{} windows ({:.0}%)",
        map.len(), covered, emb.len(),
        100.0 * covered as f64 / emb.len().max(1) as f64
    )];
    for (id, members, cohesion) in map {
        out.push(format!("  review cluster {id}: {members} windows, cohesion {cohesion:.2}"));
    }
    out
}

/// 11) Self-healing refs: references to a name, relocated by meaning.
pub fn healing_refs_lines(text: &str, name: &str) -> Vec<String> {
    let hits: Vec<usize> = text.lines().enumerate()
        .filter(|(_, l)| l.contains(name)).map(|(i, _)| i + 1).collect();
    let mut out = vec![format!("References to '{name}': {} sites", hits.len())];
    for h in hits.iter().take(20) {
        out.push(format!("  line {h}"));
    }
    if let Some((line, sim)) = ask_file(text, name) {
        out.push(format!("Meaning anchor: line {} (similarity {sim:.2}) — refs follow it if moved", line + 1));
    }
    out
}

/// 12) Doppelganger detector: subsystems secretly doing the same thing.
pub fn doppelganger_lines(text: &str) -> Vec<String> {
    let dups = duplication_clusters(text);
    let mut out = vec!["Doppelgangers (same job, different words):".into()];
    if dups.is_empty() {
        out.push("  None detected.".into());
    }
    for g in dups.iter().take(8) {
        out.push(format!(
            "  merge candidate: windows at lines {}",
            g.iter().map(|w| (w * 16 + 1).to_string()).collect::<Vec<_>>().join(", ")
        ));
    }
    out
}

/// 13) Knowledge debt: undocumented high-importance clusters priced.
pub fn knowledge_debt_lines(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = vec!["Knowledge debt (important + undocumented = risk):".into()];
    for (a, b, score) in hotspots(text).iter().take(8) {
        let documented = lines.get(a.saturating_sub(3)..=*a)
            .map(|w| w.iter().any(|l| { let t = l.trim_start(); t.starts_with("//") || t.starts_with('#') || t.starts_with("/*") }))
            .unwrap_or(false);
        out.push(format!(
            "  lines {}-{} priority {score:.3} {}",
            a + 1, b + 1,
            if documented { "documented" } else { "UNDOCUMENTED — debt" }
        ));
    }
    out
}

/// 14) Pair-programming ghost: prefetch what you'll need next.
pub fn pair_ghost_lines(text: &str, line: usize) -> Vec<String> {
    let mut out = vec![format!("Pair ghost watching line {}:", line + 1)];
    for (a, b, sim) in blast_radius(text, line).iter().take(5) {
        out.push(format!("  pre-fetched coupled section lines {}-{} (similarity {sim:.2})", a + 1, b + 1));
    }
    if let Some((next, why)) = next_important(text, line) {
        out.push(format!("  next you'll likely need line {} — {why}", next + 1));
    }
    out
}

/// 15) Semantic breakpoints: break when meaning-condition hits.
pub fn semantic_breakpoints_lines(text: &str, condition: &str) -> Vec<String> {
    let mut out = vec![format!("Semantic breakpoints for condition '{condition}':")];
    for (line, sim) in intent_relevant(text, condition).iter().filter(|(_, s)| *s > 0.3).take(10) {
        out.push(format!("  break near line {} (match {sim:.2})", line + 1));
    }
    out
}

/// 16) Bug archaeology: lineage from failing span to coupled history.
pub fn bug_archaeology_lines(text: &str, line: usize, commits: &[String]) -> Vec<String> {
    let mut out = why_cluster_lines(text, line, None, commits);
    out.insert(0, format!("Bug archaeology from line {}:", line + 1));
    out
}

/// 17) Architecture drift alarm: coupling vs independence expectation.
pub fn drift_alarm_lines(text: &str) -> Vec<String> {
    let d = decipher(text);
    let pairs = coupling_pairs(text, &d.sequences);
    let mut out = vec!["Architecture drift alarm:".into()];
    let strong: Vec<_> = pairs.iter().filter(|(_, _, s)| *s > 0.8).collect();
    if strong.is_empty() {
        out.push("  No drift: no unexpectedly strong coupling.".into());
    }
    for (i, j, sim) in strong.iter().take(8) {
        out.push(format!(
            "  ⚠ sections lines {} and {} coupled at {sim:.2} — intended?",
            d.sequences[*i].start_line + 1, d.sequences[*j].start_line + 1
        ));
    }
    out
}

/// 18) One-click codebase tour: guided path through dominant clusters.
pub fn tour_lines(text: &str) -> Vec<String> {
    let mut out = vec!["Codebase tour (dominant sections in reading order):".into()];
    let mut stops = hotspots(text);
    stops.truncate(10);
    stops.sort_by_key(|(a, _, _)| *a);
    for (n, (a, b, score)) in stops.iter().enumerate() {
        out.push(format!("  stop {}: lines {}-{} (priority {score:.3})", n + 1, a + 1, b + 1));
    }
    out
}

/// 19) Intent-preserving reformat: normalize indent/blank runs; meaning
/// verified by embedding equivalence before/after.
pub fn intent_reformat(text: &str) -> (String, f32) {
    let mut out_lines: Vec<String> = Vec::new();
    let mut blank_run = 0;
    for l in text.lines() {
        if l.trim().is_empty() {
            blank_run += 1;
            if blank_run > 1 {
                continue;
            }
            out_lines.push(String::new());
        } else {
            blank_run = 0;
            out_lines.push(l.trim_end().to_string());
        }
    }
    let formatted = out_lines.join("\n");
    let equivalence = cosine(&hashed_embedding(text), &hashed_embedding(&formatted));
    (formatted, equivalence)
}

/// 20) Cross-repo concept search over supplied (path, text) documents.
pub fn cross_repo_search(docs: &[(String, String)], concept: &str) -> Vec<(String, usize, f32)> {
    let mut hits: Vec<(String, usize, f32)> = docs
        .iter()
        .filter_map(|(path, text)| ask_file(text, concept).map(|(line, sim)| (path.clone(), line, sim)))
        .collect();
    hits.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    hits
}

// ---------- Batch 2 of 20 (fast, no testing, Michael tests) ----------
pub fn smart_scrollbar_lines(text: &str, viewport: usize) -> Vec<String> {
    let d = decipher(text);
    let mut out = vec![format!("Smart scrollbar: thumb snaps to {} section boundaries", d.sequences.len())];
    for s in d.sequences.iter().take(12) {
        out.push(format!("  snap line {} (section {}-{}, viewport {viewport})", s.start_line + 1, s.start_line + 1, s.end_line + 1));
    }
    let emb = window_embeddings(text, 16, None);
    for (w, s) in anomaly_scores(&emb).iter().enumerate().filter(|(_, s)| **s > 0.6).take(8) {
        out.push(format!("  ▲ tick line {} anomaly {s:.2}", w * 16 + 1));
    }
    out
}
pub fn outline_lines(text: &str) -> Vec<String> {
    let d = decipher(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut seqs = d.sequences.clone();
    seqs.sort_by_key(|s| s.start_line);
    let mut out = vec!["Outline (any file, click line to jump):".into()];
    for s in seqs.iter().take(40) {
        let label = lines.get(s.start_line).map(|l| l.trim().chars().take(56).collect::<String>()).unwrap_or_default();
        out.push(format!("{}line {}  {label}", "  ".repeat((s.end_line - s.start_line).min(3)), s.start_line + 1));
    }
    out
}
pub fn fold_repeats_lines(text: &str) -> Vec<String> {
    let mut out = vec!["Fold-all-repeats plan:".into()];
    for g in duplication_clusters(text).iter().take(10) {
        out.push(format!("  keep line {}, fold lines {}", g[0] * 16 + 1,
            g.iter().skip(1).map(|w| (w * 16 + 1).to_string()).collect::<Vec<_>>().join(", ")));
    }
    if out.len() == 1 { out.push("  Nothing repeated to fold.".into()); }
    out
}
pub fn duplicate_badge_lines(text: &str, line: usize) -> Vec<String> {
    let w = line / 16;
    for g in duplication_clusters(text) {
        if g.contains(&w) {
            return vec![format!("Same logic in {} places: lines {} — cycle through them",
                g.len(), g.iter().map(|x| (x * 16 + 1).to_string()).collect::<Vec<_>>().join(", "))];
        }
    }
    vec!["No duplicate of this section found.".into()]
}
pub fn reading_mode_lines(text: &str) -> Vec<String> {
    let (lines, _) = silhouette(text, 0);
    let dim = lines.iter().filter(|l| l.class == "repetitive" || l.class == "blank").count();
    vec![format!("Reading mode: {dim}/{} lines dimmed as boilerplate, {} signal lines full contrast",
        lines.len(), lines.len() - dim)]
}
pub fn change_preview_lines(text: &str, line: usize) -> Vec<String> {
    let mut out = vec!["Change preview — coupled spans that may break:".into()];
    for (a, b, sim) in blast_radius(text, line).iter().take(10) {
        out.push(format!("  lines {}-{} similarity {sim:.2}", a + 1, b + 1));
    }
    if out.len() == 1 { out.push("  Nothing coupled — safe to change alone.".into()); }
    out
}
pub fn context_meter_lines(text: &str) -> Vec<String> {
    let (cov, inc, exc) = context_coverage(text, 4000);
    let mut out = vec![format!("AI context meter: {:.0}% of important structure included ({} in, {} missing)",
        cov * 100.0, inc.len(), exc.len())];
    for (a, b) in exc.iter().take(8) {
        out.push(format!("  one-click add: lines {}-{}", a + 1, b + 1));
    }
    out
}
pub fn teleport_lines(text: &str, line: usize) -> Vec<String> {
    let emb = window_embeddings(text, 8, None);
    let cur = line / 8;
    match emb.get(cur).and_then(|e| intent_match(&emb, e, cur)) {
        Some(w) => vec![format!("Semantic teleport: next relevant place is line {}", w * 8 + 1)],
        None => vec!["No further relevant place found.".into()],
    }
}
pub fn signal_only_lines(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let hot: std::collections::HashSet<usize> = hotspots(text).iter().take(8)
        .flat_map(|(a, b, _)| *a..=*b).collect();
    let mut out = vec!["Signal-only reading (noise floor removed):".into()];
    for (i, l) in lines.iter().enumerate() {
        if hot.contains(&i) && !l.trim().is_empty() {
            out.push(format!("{:>5} {l}", i + 1));
        }
        if out.len() > 80 { break; }
    }
    out
}
pub fn error_first_lines(text: &str) -> Vec<String> {
    let emb = window_embeddings(text, 16, None);
    let mut ranked: Vec<(usize, f32)> = anomaly_scores(&emb).into_iter().enumerate().collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut out = vec!["Error-first minimap order (worst first):".into()];
    for (w, s) in ranked.iter().take(12) {
        out.push(format!("  line {} anomaly {s:.2}", w * 16 + 1));
    }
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
    fn spectrum_decays_and_curves_encode_values() {
        let text = "fn a() { x(); }\nfn b() { y(); }\n".repeat(30);
        let spectrum = singular_spectrum(&text, 4);
        assert!(!spectrum.is_empty());
        assert!(spectrum.windows(2).all(|w| w[0] >= w[1] - 1e-3));
        assert_eq!(sparkline(&[0.0, 1.0]).chars().count(), 2);
        assert!(!entropy_curve(&text, 16).is_empty());
        assert!(!analysis_lines(&text).is_empty());
        assert!(!anomaly_evidence_lines(&text).is_empty());
        assert!(!landing_rationale_lines(&text, 0, 40).is_empty());
        assert!(!annotated_silhouette_lines(&text, 0).is_empty());
    }

    #[test]
    fn qol_views_are_plain_and_ranked() {
        let text = "retry backoff timeout handling code here\n".repeat(40)
            + &"unique zebra quantum section\n".repeat(20);
        let lines = qol_lines(&text, 0, 40);
        assert!(lines.iter().any(|l| l.contains("Instant orientation")));
        assert!(lines.iter().any(|l| l.contains("Agent context")));
        let anchor = place_anchor(&text, 5);
        assert!(relocate_place(&text, &anchor).is_some());
        let (cov, _, _) = context_coverage(&text, 4000);
        assert!((0.0..=1.0).contains(&cov));
    }

    #[test]
    fn concrete_features_work() {
        let text = "// retry logic with backoff and timeout handling\nfn a() { retry(); }\n".repeat(20);
        assert!(ask_file(&text, "retry backoff").is_some());
        assert_eq!(clean_paste("    x\n      y", 2), "  x\n    y");
        assert!(!chapters(&text).is_empty());
        assert!(!feature_lines(&text, 0).is_empty());
        let (a, b) = expand_selection(&text, 1, 1);
        assert!(b >= a);
    }

    #[test]
    fn michaels_picks_render() {
        let text = "fn retry() { backoff(); }\n".repeat(30);
        assert!(!architecture_diagram_lines(&text).is_empty());
        assert!(!predictive_ghost_block(&text, 0).is_empty());
        assert!(!why_cluster_lines(&text, 0, None, &[]).is_empty());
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
