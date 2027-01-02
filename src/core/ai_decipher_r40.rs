//! Universal Structure Decipher, round-40 depth (split from ai_decipher.rs
//! to keep every file under the 3,000-line cap; same subsystem).
//! Tensor rank-k/TT/streaming, cross-file matching + settings + embedding
//! feed, scroll animation, silhouette scheduler, duplicate fold execution,
//! persisted place anchors, focus-tunnel dimming. Core only.

use super::ai_decipher::*;
use std::collections::HashMap;

// =====================================================================
// Round 40: decipher depth — tensor rank-k/TT/streaming, cross-file
// matching + settings + embedding feed, scroll animation state machine,
// silhouette resolution scheduler, duplicate fold execution, persisted
// place anchors, focus-tunnel dimming model. Core only: surfaces paint
// and gesture; everything here computes from real inputs.
// =====================================================================

// ---------- 1. Sparse tensor core, higher rank ----------
//
// Formulation: T in R^{n0 x n1 x n2} sparse COO. CP rank-k on the
// position x symbol unfolding A (scales summed) by deflation against
// the implicit residual operator R = A - sum_r sigma_r u_r v_r^T.
// R is never materialized: matvecs cost O(nnz(A) + k*(n0+n1)), so the
// approximation stays nonzeros-scaled instead of densifying as ranks
// are peeled off (the older singular_spectrum deflates stored entries
// only, which biases later ranks; this operator form is exact).
// Tucker (HOSVD-style): per-mode factor matrices from deflation on
// each mode unfolding, core G = T x0 U0^T x1 U1^T x2 U2^T accumulated
// over nonzeros only. Tensor-train: TT-SVD on successive unfoldings
// T[i,j,k] = sum_{a,b} G1[i,a] G2[a,j,b] G3[b,k]; the dense remainder
// between stages is rank-bounded (r1 x n1*n2), never n0-sized.

/// Rank-k CP/SVD approximation of a sparse unfolding, with the exact
/// residual Frobenius norm of the implicit residual operator.
#[derive(Debug, Clone, Default)]
pub struct CpDecomposition {
    pub sigmas: Vec<f32>,
    /// Left factors, one per rank, each length = row count.
    pub left: Vec<Vec<f32>>,
    /// Right factors, one per rank, each length = symbol count.
    pub right: Vec<Vec<f32>>,
    /// ||A||_F of the input unfolding.
    pub frobenius: f32,
    /// ||A - sum sigma u v^T||_F, from energy bookkeeping
    /// (sqrt(||A||^2 - sum sigma^2), clamped at zero).
    pub residual_frobenius: f32,
    /// Fraction of Frobenius energy captured, 0..=1.
    pub captured_energy: f32,
}

impl CpDecomposition {
    pub fn rank(&self) -> usize {
        self.sigmas.len()
    }
    /// Reconstructed entry A[i][j] under the rank-k approximation.
    pub fn reconstruct(&self, i: usize, j: usize) -> f32 {
        self.sigmas
            .iter()
            .zip(&self.left)
            .zip(&self.right)
            .map(|((s, u), v)| {
                s * u.get(i).copied().unwrap_or(0.0) * v.get(j).copied().unwrap_or(0.0)
            })
            .sum()
    }
}

/// One power-iteration run against the residual operator
/// R = A - sum sigma u v^T (sparse rows + low-rank correction).
fn residual_rank1(
    rows: &[Vec<(usize, f32)>],
    n_symbols: usize,
    prior: &CpDecomposition,
    iters: usize,
    warm: Option<&[f32]>,
) -> (Vec<f32>, Vec<f32>, f32) {
    let n = n_symbols.max(1);
    let mut v: Vec<f32> = match warm {
        Some(w) if w.len() == n && w.iter().any(|x| *x != 0.0) => w.to_vec(),
        _ => vec![1.0f32; n],
    };
    let normalize = |x: &mut [f32]| {
        let norm = x.iter().map(|a| a * a).sum::<f32>().sqrt().max(1e-12);
        for a in x.iter_mut() {
            *a /= norm;
        }
    };
    normalize(&mut v);
    let mut u = vec![0f32; rows.len()];
    for _ in 0..iters.max(1) {
        // u = R v
        for (i, row) in rows.iter().enumerate() {
            u[i] = row
                .iter()
                .map(|(s, w)| w * v.get(*s).copied().unwrap_or(0.0))
                .sum();
        }
        for ((sigma, pu), pv) in prior.sigmas.iter().zip(&prior.left).zip(&prior.right) {
            let dot: f32 = pv.iter().zip(&v).map(|(a, b)| a * b).sum();
            for i in 0..u.len() {
                u[i] -= sigma * pu.get(i).copied().unwrap_or(0.0) * dot;
            }
        }
        // v = R^T u, then normalize v (u renormalized after the loop).
        let mut nv = vec![0f32; n];
        for (i, row) in rows.iter().enumerate() {
            for (s, w) in row {
                if *s < nv.len() {
                    nv[*s] += w * u[i];
                }
            }
        }
        for ((sigma, pu), pv) in prior.sigmas.iter().zip(&prior.left).zip(&prior.right) {
            let dot: f32 = pu.iter().zip(&u).map(|(a, b)| a * b).sum();
            for j in 0..n {
                nv[j] -= sigma * pv.get(j).copied().unwrap_or(0.0) * dot;
            }
        }
        v = nv;
        normalize(&mut v);
    }
    // Final u = R v; sigma = ||u||.
    for (i, row) in rows.iter().enumerate() {
        u[i] = row
            .iter()
            .map(|(s, w)| w * v.get(*s).copied().unwrap_or(0.0))
            .sum();
    }
    for ((sigma, pu), pv) in prior.sigmas.iter().zip(&prior.left).zip(&prior.right) {
        let dot: f32 = pv.iter().zip(&v).map(|(a, b)| a * b).sum();
        for i in 0..u.len() {
            u[i] -= sigma * pu.get(i).copied().unwrap_or(0.0) * dot;
        }
    }
    let sigma = u.iter().map(|x| x * x).sum::<f32>().sqrt();
    if sigma > 0.0 {
        for x in &mut u {
            *x /= sigma;
        }
    }
    (u, v, sigma)
}

/// CP deflation to `max_rank` or until `energy_target` (0..=1) of the
/// Frobenius energy is captured, whichever comes first.
pub fn cp_deflation(
    rows: &[Vec<(usize, f32)>],
    n_symbols: usize,
    max_rank: usize,
    energy_target: f32,
) -> CpDecomposition {
    let frobenius = rows
        .iter()
        .flat_map(|r| r.iter().map(|(_, w)| w * w))
        .sum::<f32>()
        .sqrt();
    let mut out = CpDecomposition {
        frobenius,
        ..Default::default()
    };
    if frobenius <= 0.0 || rows.is_empty() {
        return out;
    }
    let target = energy_target.clamp(0.0, 1.0);
    for _ in 0..max_rank.max(1) {
        let (u, v, sigma) = residual_rank1(rows, n_symbols, &out, 40, None);
        if sigma < 1e-7 {
            break;
        }
        out.sigmas.push(sigma);
        out.left.push(u);
        out.right.push(v);
        let captured: f32 =
            out.sigmas.iter().map(|s| s * s).sum::<f32>() / (frobenius * frobenius).max(1e-12);
        out.captured_energy = captured.min(1.0);
        if out.captured_energy >= target {
            break;
        }
    }
    let residual_sq =
        (frobenius * frobenius - out.sigmas.iter().map(|s| s * s).sum::<f32>()).max(0.0);
    out.residual_frobenius = residual_sq.sqrt();
    out
}

/// Spectrum-driven rank choice: smallest rank reaching the energy
/// target, plus the spectrum knee (max distance from the chord), so a
/// caller can pick energy-rank or knee-rank with both numbers shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RankChoice {
    pub rank: usize,
    pub captured_energy: f32,
    pub residual_ratio: f32,
    pub knee_rank: usize,
}

pub fn choose_rank(spectrum: &[f32], energy_target: f32, max_rank: usize) -> RankChoice {
    if spectrum.is_empty() {
        return RankChoice {
            rank: 0,
            captured_energy: 0.0,
            residual_ratio: 1.0,
            knee_rank: 0,
        };
    }
    let total: f32 = spectrum.iter().map(|s| s * s).sum::<f32>().max(1e-12);
    let target = energy_target.clamp(0.0, 1.0);
    let cap = max_rank.max(1).min(spectrum.len());
    let mut cum = 0f32;
    let mut rank = cap;
    for (i, s) in spectrum.iter().take(cap).enumerate() {
        cum += s * s;
        if cum / total >= target {
            rank = i + 1;
            break;
        }
    }
    let captured: f32 = spectrum.iter().take(rank).map(|s| s * s).sum::<f32>() / total;
    // Knee: point farthest from the chord first->last (normalized axes).
    let (mut knee_rank, mut best) = (1usize, -1f32);
    if spectrum.len() > 2 {
        let (x1, y1) = (0f32, spectrum[0]);
        let (x2, y2) = ((spectrum.len() - 1) as f32, spectrum[spectrum.len() - 1]);
        let denom = ((y2 - y1).powi(2) + (x2 - x1).powi(2)).sqrt().max(1e-12);
        for (i, s) in spectrum.iter().enumerate() {
            let d = ((y2 - y1) * i as f32 - (x2 - x1) * s + x2 * y1 - y2 * x1).abs() / denom;
            if d > best {
                best = d;
                knee_rank = i + 1;
            }
        }
    }
    RankChoice {
        rank,
        captured_energy: captured.min(1.0),
        residual_ratio: (1.0 - captured.min(1.0)).sqrt(),
        knee_rank,
    }
}

/// Tucker/HOSVD approximation: per-mode orthonormal factors (rows are
/// mode indices, columns are factor components) + dense core.
#[derive(Debug, Clone, Default)]
pub struct TuckerApproximation {
    pub ranks: [usize; 3],
    /// factors[m][index][component]
    pub factors: [Vec<Vec<f32>>; 3],
    /// Core flattened row-major [r0][r1][r2].
    pub core: Vec<f32>,
    pub frobenius: f32,
    /// sqrt(max(0, ||T||^2 - ||G||^2)); exact when factors are
    /// orthonormal, an upper-bound estimate otherwise.
    pub residual_frobenius: f32,
}

impl TuckerApproximation {
    pub fn reconstruct(&self, idx: [usize; 3]) -> f32 {
        let [r0, r1, r2] = self.ranks;
        let mut sum = 0f32;
        for a in 0..r0 {
            let fa = self.factors[0]
                .get(idx[0])
                .and_then(|r| r.get(a))
                .copied()
                .unwrap_or(0.0);
            if fa == 0.0 {
                continue;
            }
            for b in 0..r1 {
                let fb = self.factors[1]
                    .get(idx[1])
                    .and_then(|r| r.get(b))
                    .copied()
                    .unwrap_or(0.0);
                if fb == 0.0 {
                    continue;
                }
                for c in 0..r2 {
                    let fc = self.factors[2]
                        .get(idx[2])
                        .and_then(|r| r.get(c))
                        .copied()
                        .unwrap_or(0.0);
                    sum += fa * fb * fc * self.core[(a * r1 + b) * r2 + c];
                }
            }
        }
        sum
    }
}

/// Sparse rows of the mode-`mode` unfolding: row = mode index,
/// column = the other two indices flattened.
fn mode_unfolding(t: &SparseTensor, mode: usize) -> (Vec<Vec<(usize, f32)>>, usize) {
    let others: Vec<usize> = (0..3).filter(|m| *m != mode).collect();
    let n_cols = t.dims[others[0]] * t.dims[others[1]];
    let mut acc: Vec<HashMap<usize, f32>> = vec![HashMap::new(); t.dims[mode]];
    for (c, v) in t.coords.iter().zip(&t.values) {
        let col = c[others[0]] * t.dims[others[1]] + c[others[1]];
        *acc[c[mode]].entry(col).or_insert(0.0) += v;
    }
    (
        acc.into_iter()
            .map(|m| {
                let mut r: Vec<(usize, f32)> = m.into_iter().collect();
                r.sort_by_key(|(s, _)| *s);
                r
            })
            .collect(),
        n_cols,
    )
}

pub fn tucker_approximation(t: &SparseTensor, ranks: [usize; 3]) -> TuckerApproximation {
    let frobenius = t.values.iter().map(|v| v * v).sum::<f32>().sqrt();
    let mut factors: [Vec<Vec<f32>>; 3] = Default::default();
    let mut eff_ranks = [0usize; 3];
    for mode in 0..3 {
        let want = ranks[mode].max(1).min(t.dims[mode].max(1));
        let (rows, n_cols) = mode_unfolding(t, mode);
        let cp = cp_deflation(&rows, n_cols, want, 1.0);
        eff_ranks[mode] = cp.rank().max(1);
        // Transpose left factors into [index][component]; pad with a
        // zero component if the unfolding was rank-deficient so core
        // indexing stays rectangular.
        let mut f = vec![vec![0f32; eff_ranks[mode]]; t.dims[mode]];
        for (comp, u) in cp.left.iter().enumerate() {
            for (i, x) in u.iter().enumerate() {
                if i < f.len() {
                    f[i][comp] = *x;
                }
            }
        }
        factors[mode] = f;
    }
    let [r0, r1, r2] = eff_ranks;
    let mut core = vec![0f32; r0 * r1 * r2];
    for (c, v) in t.coords.iter().zip(&t.values) {
        for a in 0..r0 {
            let fa = factors[0][c[0]][a];
            if fa == 0.0 {
                continue;
            }
            for b in 0..r1 {
                let fb = factors[1][c[1]][b];
                if fb == 0.0 {
                    continue;
                }
                for d in 0..r2 {
                    core[(a * r1 + b) * r2 + d] += v * fa * fb * factors[2][c[2]][d];
                }
            }
        }
    }
    let core_sq: f32 = core.iter().map(|x| x * x).sum();
    TuckerApproximation {
        ranks: eff_ranks,
        factors,
        core,
        frobenius,
        residual_frobenius: (frobenius * frobenius - core_sq).max(0.0).sqrt(),
    }
}

/// Tensor-train approximation of the order-3 tensor:
/// T[i,j,k] ~= sum_{a<r1, b<r2} g1[i][a] * g2[a][j][b] * g3[b][k].
#[derive(Debug, Clone, Default)]
pub struct TensorTrain {
    pub ranks: [usize; 2],
    pub g1: Vec<Vec<f32>>,      // [n0][r1]
    pub g2: Vec<Vec<Vec<f32>>>, // [r1][n1][r2]
    pub g3: Vec<Vec<f32>>,      // [r2][n2]
    pub stage_sigmas: [Vec<f32>; 2],
    pub frobenius: f32,
}

impl TensorTrain {
    pub fn reconstruct(&self, idx: [usize; 3]) -> f32 {
        let mut sum = 0f32;
        for a in 0..self.ranks[0] {
            let ga = self
                .g1
                .get(idx[0])
                .and_then(|r| r.get(a))
                .copied()
                .unwrap_or(0.0);
            if ga == 0.0 {
                continue;
            }
            for b in 0..self.ranks[1] {
                let gb = self
                    .g2
                    .get(a)
                    .and_then(|m| m.get(idx[1]))
                    .and_then(|r| r.get(b))
                    .copied()
                    .unwrap_or(0.0);
                let gc = self
                    .g3
                    .get(b)
                    .and_then(|r| r.get(idx[2]))
                    .copied()
                    .unwrap_or(0.0);
                sum += ga * gb * gc;
            }
        }
        sum
    }
}

pub fn tensor_train_approximation(t: &SparseTensor, max_rank: usize) -> TensorTrain {
    let frobenius = t.values.iter().map(|v| v * v).sum::<f32>().sqrt();
    // Stage 1: mode-0 unfolding (n0 x n1*n2), deflation.
    let (rows0, n_cols0) = mode_unfolding(t, 0);
    let cp1 = cp_deflation(&rows0, n_cols0, max_rank.max(1), 1.0);
    let r1 = cp1.rank().max(1);
    let mut g1 = vec![vec![0f32; r1]; t.dims[0]];
    for (a, u) in cp1.left.iter().enumerate() {
        for (i, x) in u.iter().enumerate() {
            if i < g1.len() {
                g1[i][a] = *x;
            }
        }
    }
    // Remainder M[a][j*n2+k] = sigma_a * v_a[j*n2+k] (rank-bounded dense).
    let n1n2 = t.dims[1] * t.dims[2];
    let mut remainder = vec![vec![0f32; n1n2]; r1];
    for (a, v) in cp1.right.iter().enumerate() {
        for (col, x) in v.iter().enumerate() {
            remainder[a][col] = cp1.sigmas[a] * x;
        }
    }
    // Stage 2: reshape remainder to (r1*n1) x n2 and deflate again.
    let mut rows2: Vec<Vec<(usize, f32)>> = vec![Vec::new(); r1 * t.dims[1]];
    for a in 0..r1 {
        for j in 0..t.dims[1] {
            for k in 0..t.dims[2] {
                let val = remainder[a][j * t.dims[2] + k];
                if val != 0.0 {
                    rows2[a * t.dims[1] + j].push((k, val));
                }
            }
        }
    }
    let cp2 = cp_deflation(&rows2, t.dims[2], max_rank.max(1), 1.0);
    let r2 = cp2.rank().max(1);
    let mut g2 = vec![vec![vec![0f32; r2]; t.dims[1]]; r1];
    for (b, u) in cp2.left.iter().enumerate() {
        for (row, x) in u.iter().enumerate() {
            let (a, j) = (row / t.dims[1].max(1), row % t.dims[1].max(1));
            if a < r1 && j < t.dims[1] {
                g2[a][j][b] = *x;
            }
        }
    }
    let mut g3 = vec![vec![0f32; t.dims[2]]; r2];
    for (b, v) in cp2.right.iter().enumerate() {
        for (k, x) in v.iter().enumerate() {
            if k < t.dims[2] {
                g3[b][k] = cp2.sigmas[b] * x;
            }
        }
    }
    TensorTrain {
        ranks: [r1, r2],
        g1,
        g2,
        g3,
        stage_sigmas: [cp1.sigmas, cp2.sigmas],
        frobenius,
    }
}

/// Streaming sparse tensor: incremental coordinate updates with
/// duplicate merging, near-zero pruning, dimension growth and an
/// incrementally maintained Frobenius norm — cost per batch is
/// O(batch), never O(document). Warm-started rank-1 refresh reuses the
/// previous right factor so a streaming buffer re-deciphers in a few
/// power iterations instead of from scratch.
#[derive(Debug, Clone, Default)]
pub struct StreamingTensor {
    pub tensor: SparseTensor,
    index: HashMap<[usize; 3], usize>,
    frobenius_sq: f64,
    pub updates: u64,
    pub version: u64,
}

impl StreamingTensor {
    pub fn new(dims: [usize; 3]) -> Self {
        Self {
            tensor: SparseTensor::new(dims),
            ..Default::default()
        }
    }

    pub fn frobenius(&self) -> f32 {
        self.frobenius_sq.max(0.0).sqrt() as f32
    }

    /// Add `delta` at `coord` (merging with any existing entry).
    /// Returns the new value at the coordinate.
    pub fn add(&mut self, coord: [usize; 3], delta: f32) -> f32 {
        for m in 0..3 {
            if coord[m] >= self.tensor.dims[m] {
                self.tensor.dims[m] = coord[m] + 1;
            }
        }
        self.updates += 1;
        if let Some(&i) = self.index.get(&coord) {
            let old = self.tensor.values[i];
            let new = old + delta;
            self.frobenius_sq += (new as f64).powi(2) - (old as f64).powi(2);
            self.tensor.values[i] = new;
            self.version += 1;
            new
        } else {
            if delta == 0.0 {
                return 0.0;
            }
            self.index.insert(coord, self.tensor.values.len());
            self.tensor.coords.push(coord);
            self.tensor.values.push(delta);
            self.frobenius_sq += (delta as f64).powi(2);
            self.version += 1;
            delta
        }
    }

    /// Apply a batch of (coord, delta) updates; returns entries touched.
    pub fn apply_batch(&mut self, batch: &[([usize; 3], f32)]) -> usize {
        for (coord, delta) in batch {
            self.add(*coord, *delta);
        }
        batch.len()
    }

    /// Drop entries at/below `eps` (compaction; rebuilds the index).
    /// Returns how many nonzeros were pruned.
    pub fn prune(&mut self, eps: f32) -> usize {
        let before = self.tensor.nnz();
        let mut coords = Vec::with_capacity(before);
        let mut values = Vec::with_capacity(before);
        self.index.clear();
        self.frobenius_sq = 0.0;
        for (c, v) in self.tensor.coords.iter().zip(&self.tensor.values) {
            if v.abs() > eps {
                self.index.insert(*c, values.len());
                coords.push(*c);
                values.push(*v);
                self.frobenius_sq += (*v as f64).powi(2);
            }
        }
        self.tensor.coords = coords;
        self.tensor.values = values;
        self.version += 1;
        before - self.tensor.nnz()
    }

    /// Exponential forgetting: scale every stored value by `factor`
    /// (0..1) so stale structure decays as new content streams in.
    pub fn decay(&mut self, factor: f32) {
        let f = factor.clamp(0.0, 1.0);
        for v in &mut self.tensor.values {
            *v *= f;
        }
        self.frobenius_sq *= (f as f64).powi(2);
        self.version += 1;
    }

    /// Warm-started dominant structure of the current unfolding.
    pub fn dominant(&self, warm: Option<&[f32]>, iters: usize) -> (Vec<f32>, Vec<f32>, f32) {
        let rows = self.tensor.unfold_position_symbol();
        let empty = CpDecomposition::default();
        residual_rank1(&rows, self.tensor.dims[1], &empty, iters, warm)
    }
}

// ---------- 2. Cross-file matching, settings, embedding feed ----------

/// Where window embeddings come from. The BGE model path
/// (`crate::embeddings::embed_texts`) needs an HTTP agent + endpoint
/// owned by the app layer, so core takes it through the
/// [`EmbeddingFeed`] trait; the hashed fallback is always labeled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbeddingSource {
    /// Caller-supplied model vectors (e.g. BGE via the app layer).
    Model,
    /// Deterministic hashed n-grams: lexical similarity only.
    HashedFallback,
}

impl EmbeddingSource {
    pub fn label(&self) -> &'static str {
        match self {
            EmbeddingSource::Model => "model embeddings",
            EmbeddingSource::HashedFallback => {
                "hashed n-gram fallback (lexical, not model semantics)"
            }
        }
    }
}

/// App-layer bridge for real model embeddings (BGE). Implementors wrap
/// `crate::embeddings::embed_texts_bounded`; core never does HTTP.
pub trait EmbeddingFeed {
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String>;
    fn source_label(&self) -> &str;
    /// False for the hashed fallback feed, so its output is never
    /// dressed up as model embeddings.
    fn is_model(&self) -> bool {
        true
    }
}

/// The labeled fallback as a feed, for callers that want one code path.
pub struct HashedEmbeddingFeed;

impl EmbeddingFeed for HashedEmbeddingFeed {
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        Ok(texts.iter().map(|t| hashed_embedding(t)).collect())
    }
    fn source_label(&self) -> &str {
        EmbeddingSource::HashedFallback.label()
    }
    fn is_model(&self) -> bool {
        false
    }
}

/// Window embeddings through a feed, with honest fallback: any feed
/// error or short/mismatched reply falls back to hashed vectors and
/// says so in the returned label (never silently pretends model).
pub fn window_embeddings_with_feed(
    text: &str,
    window_lines: usize,
    feed: Option<&dyn EmbeddingFeed>,
) -> (Vec<Vec<f32>>, EmbeddingSource, String) {
    let lines: Vec<&str> = text.lines().collect();
    let windows: Vec<String> = lines
        .chunks(window_lines.max(1))
        .map(|c| c.join("\n"))
        .collect();
    if let Some(feed) = feed {
        match feed.embed(&windows) {
            Ok(vectors)
                if vectors.len() == windows.len() && vectors.iter().all(|v| !v.is_empty()) =>
            {
                let label = feed.source_label().to_string();
                let source = if feed.is_model() {
                    EmbeddingSource::Model
                } else {
                    EmbeddingSource::HashedFallback
                };
                return (vectors, source, label);
            }
            Ok(_) => {
                return (
                    windows.iter().map(|w| hashed_embedding(w)).collect(),
                    EmbeddingSource::HashedFallback,
                    format!(
                        "{} — feed returned mismatched vectors",
                        EmbeddingSource::HashedFallback.label()
                    ),
                );
            }
            Err(e) => {
                return (
                    windows.iter().map(|w| hashed_embedding(w)).collect(),
                    EmbeddingSource::HashedFallback,
                    format!(
                        "{} — feed error: {e}",
                        EmbeddingSource::HashedFallback.label()
                    ),
                );
            }
        }
    }
    (
        windows.iter().map(|w| hashed_embedding(w)).collect(),
        EmbeddingSource::HashedFallback,
        EmbeddingSource::HashedFallback.label().to_string(),
    )
}

/// Decipher toggles/thresholds as one validated model. Surfaces bind
/// their settings UI to this; every field changes real behavior in the
/// functions that take it. Serializes to/from JSON for settings files.
#[derive(Debug, Clone, PartialEq)]
pub struct DecipherSettings {
    pub enabled: bool,
    pub semantic_scroll: bool,
    pub silhouette_preview: bool,
    pub focus_tunnel: bool,
    pub fold_repeats: bool,
    pub place_anchors: bool,
    pub cross_file_matching: bool,
    pub prefer_model_embeddings: bool,
    /// Window size (lines) for embedding windows.
    pub window_lines: usize,
    /// Cosine floor for duplicate/cross-file matching, 0..1.
    pub match_threshold: f32,
    /// Focus-tunnel dimming strength, 0..1.
    pub focus_strength: f32,
    /// Cap on cross-file matches returned.
    pub max_matches: usize,
}

impl Default for DecipherSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            semantic_scroll: true,
            silhouette_preview: true,
            focus_tunnel: true,
            fold_repeats: true,
            place_anchors: true,
            cross_file_matching: true,
            prefer_model_embeddings: true,
            window_lines: 16,
            match_threshold: 0.82,
            focus_strength: 0.75,
            max_matches: 64,
        }
    }
}

impl DecipherSettings {
    /// Clamp every numeric field into its valid range (in place).
    pub fn validate(&mut self) {
        self.window_lines = self.window_lines.clamp(1, 512);
        self.match_threshold = self.match_threshold.clamp(0.0, 1.0);
        self.focus_strength = self.focus_strength.clamp(0.0, 1.0);
        self.max_matches = self.max_matches.clamp(1, 4096);
    }

    pub fn to_json(&self) -> String {
        serde_json::json!({
            "enabled": self.enabled,
            "semantic_scroll": self.semantic_scroll,
            "silhouette_preview": self.silhouette_preview,
            "focus_tunnel": self.focus_tunnel,
            "fold_repeats": self.fold_repeats,
            "place_anchors": self.place_anchors,
            "cross_file_matching": self.cross_file_matching,
            "prefer_model_embeddings": self.prefer_model_embeddings,
            "window_lines": self.window_lines,
            "match_threshold": self.match_threshold,
            "focus_strength": self.focus_strength,
            "max_matches": self.max_matches,
        })
        .to_string()
    }

    /// Parse settings JSON; missing fields keep defaults, unknown
    /// fields are ignored, malformed JSON is an error (never a
    /// silent reset to defaults).
    pub fn from_json(text: &str) -> Result<Self, String> {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("decipher settings: {e}"))?;
        let mut s = Self::default();
        let get_bool = |key: &str, slot: &mut bool| {
            if let Some(v) = value.get(key).and_then(|v| v.as_bool()) {
                *slot = v;
            }
        };
        get_bool("enabled", &mut s.enabled);
        get_bool("semantic_scroll", &mut s.semantic_scroll);
        get_bool("silhouette_preview", &mut s.silhouette_preview);
        get_bool("focus_tunnel", &mut s.focus_tunnel);
        get_bool("fold_repeats", &mut s.fold_repeats);
        get_bool("place_anchors", &mut s.place_anchors);
        get_bool("cross_file_matching", &mut s.cross_file_matching);
        get_bool("prefer_model_embeddings", &mut s.prefer_model_embeddings);
        if let Some(v) = value.get("window_lines").and_then(|v| v.as_u64()) {
            s.window_lines = v as usize;
        }
        if let Some(v) = value.get("match_threshold").and_then(|v| v.as_f64()) {
            s.match_threshold = v as f32;
        }
        if let Some(v) = value.get("focus_strength").and_then(|v| v.as_f64()) {
            s.focus_strength = v as f32;
        }
        if let Some(v) = value.get("max_matches").and_then(|v| v.as_u64()) {
            s.max_matches = v as usize;
        }
        s.validate();
        Ok(s)
    }
}

/// One cross-file meaning match: window in file A ~ window in file B.
#[derive(Debug, Clone, PartialEq)]
pub struct CrossFileMatch {
    pub file_a: String,
    pub line_a: usize,
    pub file_b: String,
    pub line_b: usize,
    pub similarity: f32,
}

/// Cross-file sequence matching: embedding windows from every document
/// compared across files (never within the same file), ranked by
/// similarity. This is the "same logic in another file" engine behind
/// duplicate badges spanning a workspace. Honors settings toggles:
/// disabled/cross-file-off returns empty rather than computing anyway.
pub fn cross_file_sequence_matches(
    docs: &[(String, String)],
    settings: &DecipherSettings,
    feed: Option<&dyn EmbeddingFeed>,
) -> (Vec<CrossFileMatch>, EmbeddingSource, String) {
    if !settings.enabled || !settings.cross_file_matching {
        return (
            Vec::new(),
            EmbeddingSource::HashedFallback,
            "cross-file matching disabled in decipher settings".to_string(),
        );
    }
    let mut windows: Vec<(usize, usize, Vec<f32>)> = Vec::new(); // (doc, line, emb)
    let mut source = EmbeddingSource::HashedFallback;
    let mut label = EmbeddingSource::HashedFallback.label().to_string();
    for (doc_idx, (_, text)) in docs.iter().enumerate() {
        let (emb, src, lbl) = window_embeddings_with_feed(text, settings.window_lines, feed);
        if src == EmbeddingSource::Model {
            source = src;
            label = lbl;
        }
        for (w, e) in emb.into_iter().enumerate() {
            windows.push((doc_idx, w * settings.window_lines, e));
        }
    }
    let mut matches = Vec::new();
    for i in 0..windows.len() {
        for j in (i + 1)..windows.len() {
            if windows[i].0 == windows[j].0 {
                continue;
            }
            let sim = cosine(&windows[i].2, &windows[j].2);
            if sim >= settings.match_threshold {
                matches.push(CrossFileMatch {
                    file_a: docs[windows[i].0].0.clone(),
                    line_a: windows[i].1,
                    file_b: docs[windows[j].0].0.clone(),
                    line_b: windows[j].1,
                    similarity: sim,
                });
            }
        }
    }
    matches.sort_by(|a, b| {
        b.similarity
            .partial_cmp(&a.similarity)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    matches.truncate(settings.max_matches);
    (matches, source, label)
}

// ---------- 3. Semantic scroll landing: live animation ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollAnimState {
    Running,
    Settled,
    Cancelled,
}

/// Live scroll animation state machine over a [`ScrollLanding`]:
/// surfaces call `tick(dt)` per frame and paint the returned offset
/// (fractional line); user input calls `cancel()`. Landing guarantee:
/// once elapsed >= duration the offset is exactly the target line and
/// state is Settled — the fling cannot die short or drift past.
#[derive(Debug, Clone)]
pub struct ScrollAnimation {
    pub start_line: f64,
    pub target_line: f64,
    pub decay_per_sec: f64,
    pub duration_sec: f64,
    pub overshoot_lines: f64,
    pub elapsed_sec: f64,
    pub offset: f64,
    pub state: ScrollAnimState,
}

impl ScrollAnimation {
    pub fn from_landing(landing: &ScrollLanding, from_line: usize) -> Self {
        Self {
            start_line: from_line as f64,
            target_line: landing.landing_line as f64,
            decay_per_sec: landing.decay_per_sec.max(0.01),
            duration_sec: landing.duration_sec.max(0.01),
            overshoot_lines: landing.overshoot_lines,
            elapsed_sec: 0.0,
            offset: from_line as f64,
            state: if (landing.landing_line as f64 - from_line as f64).abs() < 0.5 {
                ScrollAnimState::Settled
            } else {
                ScrollAnimState::Running
            },
        }
    }

    /// Direct construction (e.g. teleport-to-anchor with settle).
    pub fn new(from_line: f64, target_line: f64, duration_sec: f64) -> Self {
        let duration = duration_sec.max(0.01);
        Self {
            start_line: from_line,
            target_line,
            // Decay solved so ~95% of travel completes by duration.
            decay_per_sec: (20.0f64).ln() / duration,
            duration_sec: duration,
            overshoot_lines: ((target_line - from_line).abs() * 0.02).min(3.0),
            elapsed_sec: 0.0,
            offset: from_line,
            state: if (target_line - from_line).abs() < 0.5 {
                ScrollAnimState::Settled
            } else {
                ScrollAnimState::Running
            },
        }
    }

    pub fn is_running(&self) -> bool {
        self.state == ScrollAnimState::Running
    }

    pub fn progress(&self) -> f64 {
        (self.elapsed_sec / self.duration_sec).clamp(0.0, 1.0)
    }

    /// Advance by `dt` seconds; returns the fractional-line offset to
    /// paint. Exponential approach (physics feel) + one overshoot
    /// bump that settles to zero; exact target at/after duration.
    pub fn tick(&mut self, dt: f64) -> f64 {
        if self.state != ScrollAnimState::Running {
            return self.offset;
        }
        self.elapsed_sec += dt.max(0.0);
        if self.elapsed_sec >= self.duration_sec {
            self.elapsed_sec = self.duration_sec;
            self.offset = self.target_line;
            self.state = ScrollAnimState::Settled;
            return self.offset;
        }
        let t = self.elapsed_sec;
        let decay = (-self.decay_per_sec * t).exp();
        let direction = (self.target_line - self.start_line).signum();
        let overshoot =
            self.overshoot_lines * (std::f64::consts::PI * t / self.duration_sec).sin() * decay;
        self.offset =
            self.target_line + (self.start_line - self.target_line) * decay + overshoot * direction;
        self.offset
    }

    /// User grabbed the scroll: freeze exactly where it is.
    pub fn cancel(&mut self) -> f64 {
        if self.state == ScrollAnimState::Running {
            self.state = ScrollAnimState::Cancelled;
        }
        self.offset
    }

    /// Retarget mid-flight (new fling from the current offset).
    pub fn retarget(&mut self, landing: &ScrollLanding) {
        let from = self.offset;
        *self = Self::from_landing(landing, from.round().max(0.0) as usize);
        self.start_line = from;
        self.offset = from;
        if (self.target_line - from).abs() >= 0.5 {
            self.state = ScrollAnimState::Running;
        }
    }
}

// ---------- 4. Silhouette streaming preview: resolution scheduler ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionState {
    /// Skeleton only (shape/class/cluster) — paintable, never blank.
    Skeleton,
    /// Fetch/parse in flight.
    Sharpening,
    /// Real text resolved.
    Resolved,
}

/// Viewport-first resolution scheduler over silhouette regions.
/// Invariant (no-blank): every line has a skeleton from construction,
/// so a surface can always paint shape immediately; regions then
/// sharpen nearest-the-viewport first as budget allows.
#[derive(Debug, Clone)]
pub struct SilhouetteScheduler {
    pub lines: Vec<SilhouetteLine>,
    pub region_lines: usize,
    pub states: Vec<RegionState>,
    pub viewport_line: usize,
}

impl SilhouetteScheduler {
    pub fn new(text: &str, viewport_line: usize, region_lines: usize) -> Self {
        let (lines, _) = silhouette(text, viewport_line);
        let region_lines = region_lines.max(1);
        let n_regions = lines.len().div_ceil(region_lines);
        Self {
            lines,
            region_lines,
            states: vec![RegionState::Skeleton; n_regions],
            viewport_line,
        }
    }

    pub fn region_count(&self) -> usize {
        self.states.len()
    }

    pub fn region_of_line(&self, line: usize) -> usize {
        (line / self.region_lines).min(self.states.len().saturating_sub(1))
    }

    /// Skeleton for any line, always present (no-blank invariant);
    /// `None` only past the end of the buffer.
    pub fn skeleton_for_line(&self, line: usize) -> Option<&SilhouetteLine> {
        self.lines.get(line)
    }

    pub fn line_state(&self, line: usize) -> Option<RegionState> {
        self.states.get(self.region_of_line(line)).copied()
    }

    /// Move the viewport; unresolved regions reprioritize around it.
    pub fn set_viewport(&mut self, viewport_line: usize) {
        self.viewport_line = viewport_line;
    }

    /// Region ids in resolution order: nearest region center to the
    /// viewport first, unresolved only.
    pub fn priority_order(&self) -> Vec<usize> {
        let mut ids: Vec<usize> = (0..self.states.len())
            .filter(|i| self.states[*i] == RegionState::Skeleton)
            .collect();
        let center = |i: usize| i * self.region_lines + self.region_lines / 2;
        ids.sort_by_key(|i| (center(*i) as i64 - self.viewport_line as i64).abs());
        ids
    }

    /// Take up to `budget` regions to sharpen now (marks them
    /// Sharpening so concurrent batches never double-fetch).
    pub fn next_batch(&mut self, budget: usize) -> Vec<usize> {
        let batch: Vec<usize> = self.priority_order().into_iter().take(budget).collect();
        for id in &batch {
            self.states[*id] = RegionState::Sharpening;
        }
        batch
    }

    /// Mark a region's real text as arrived; its lines flip resolved.
    pub fn mark_resolved(&mut self, region: usize) {
        if region >= self.states.len() {
            return;
        }
        self.states[region] = RegionState::Resolved;
        let lo = region * self.region_lines;
        let hi = (lo + self.region_lines).min(self.lines.len());
        for line in &mut self.lines[lo..hi] {
            line.resolved = true;
        }
    }

    /// A sharpening region failed/was abandoned: back to skeleton so
    /// it is retried by a later batch instead of stuck.
    pub fn mark_failed(&mut self, region: usize) {
        if self.states.get(region) == Some(&RegionState::Sharpening) {
            self.states[region] = RegionState::Skeleton;
        }
    }

    pub fn resolved_fraction(&self) -> f32 {
        if self.states.is_empty() {
            return 1.0;
        }
        self.states
            .iter()
            .filter(|s| **s == RegionState::Resolved)
            .count() as f32
            / self.states.len() as f32
    }

    pub fn is_complete(&self) -> bool {
        self.states.iter().all(|s| *s == RegionState::Resolved)
    }
}

// ---------- 5. Duplicate-meaning collapse: fold execution ----------

/// One foldable duplicate span (inclusive line range) and the canonical
/// occurrence that stays visible.
#[derive(Debug, Clone, PartialEq)]
pub struct FoldRange {
    pub start_line: usize,
    pub end_line: usize,
    pub canonical_start: usize,
    pub cluster_id: usize,
    /// 1-based position within its duplicate cluster (badge "2/4").
    pub member_index: usize,
    pub member_count: usize,
}

/// Executable fold-all-repeats plan: canonical windows stay, every
/// other member of each duplicate cluster becomes a fold range.
/// Ranges are sorted, non-overlapping and clamped to the buffer.
#[derive(Debug, Clone, Default)]
pub struct DuplicateFoldPlan {
    pub folds: Vec<FoldRange>,
    /// Cluster member start lines per cluster id (badge cycling).
    pub clusters: Vec<Vec<usize>>,
    pub total_lines: usize,
    pub window_lines: usize,
}

pub fn plan_duplicate_folds(
    text: &str,
    settings: &DecipherSettings,
    feed: Option<&dyn EmbeddingFeed>,
) -> DuplicateFoldPlan {
    let total_lines = text.lines().count();
    let window = settings.window_lines.max(1);
    let mut plan = DuplicateFoldPlan {
        total_lines,
        window_lines: window,
        ..Default::default()
    };
    if !settings.enabled || !settings.fold_repeats || total_lines == 0 {
        return plan;
    }
    let (emb, _, _) = window_embeddings_with_feed(text, window, feed);
    let ids = cluster(&emb, settings.match_threshold);
    let n = ids.iter().max().map(|m| m + 1).unwrap_or(0);
    for id in 0..n {
        let members: Vec<usize> = ids
            .iter()
            .enumerate()
            .filter(|(_, c)| **c == id)
            .map(|(w, _)| w * window)
            .collect();
        if members.len() < 2 {
            continue;
        }
        let cluster_id = plan.clusters.len();
        for (idx, start) in members.iter().enumerate().skip(1) {
            plan.folds.push(FoldRange {
                start_line: *start,
                end_line: (*start + window - 1).min(total_lines - 1),
                canonical_start: members[0],
                cluster_id,
                member_index: idx + 1,
                member_count: members.len(),
            });
        }
        plan.clusters.push(members);
    }
    plan.folds.sort_by_key(|f| f.start_line);
    // Windows are disjoint by construction; drop any overlap anyway so
    // a surface applying ranges blindly can never double-fold a line.
    let mut last_end: Option<usize> = None;
    plan.folds.retain(|f| {
        let keep = last_end.map(|e| f.start_line > e).unwrap_or(true);
        if keep {
            last_end = Some(f.end_line);
        }
        keep
    });
    plan
}

/// Applied fold state: which plan folds are currently collapsed, plus
/// the badge-cycle cursor. Surfaces render from this; expand-in-place
/// is per-fold and reversible without replanning.
#[derive(Debug, Clone)]
pub struct AppliedFolds {
    pub plan: DuplicateFoldPlan,
    pub collapsed: Vec<bool>,
    cycle_cursor: HashMap<usize, usize>, // cluster_id -> member index last visited
}

impl AppliedFolds {
    /// Apply a plan: every fold starts collapsed (fold-all-repeats).
    pub fn apply(plan: DuplicateFoldPlan) -> Self {
        let collapsed = vec![true; plan.folds.len()];
        Self {
            plan,
            collapsed,
            cycle_cursor: HashMap::new(),
        }
    }

    pub fn is_folded(&self, line: usize) -> bool {
        self.plan
            .folds
            .iter()
            .zip(&self.collapsed)
            .any(|(f, c)| *c && line >= f.start_line && line <= f.end_line)
    }

    /// Lines hidden by currently-collapsed folds.
    pub fn hidden_lines(&self) -> usize {
        self.plan
            .folds
            .iter()
            .zip(&self.collapsed)
            .filter(|(_, c)| **c)
            .map(|(f, _)| f.end_line - f.start_line + 1)
            .sum()
    }

    pub fn visible_line_count(&self) -> usize {
        self.plan.total_lines.saturating_sub(self.hidden_lines())
    }

    /// Expand one fold in place (badge click); returns its range.
    pub fn expand(&mut self, fold_index: usize) -> Option<FoldRange> {
        if fold_index < self.collapsed.len() {
            self.collapsed[fold_index] = false;
            self.plan.folds.get(fold_index).cloned()
        } else {
            None
        }
    }

    pub fn collapse(&mut self, fold_index: usize) -> bool {
        if fold_index < self.collapsed.len() {
            self.collapsed[fold_index] = true;
            true
        } else {
            false
        }
    }

    pub fn expand_all(&mut self) {
        for c in &mut self.collapsed {
            *c = false;
        }
    }

    /// Badge text for a line inside a duplicate cluster, e.g.
    /// "duplicate 2/4 — canonical at line 17" (1-based for display).
    pub fn badge_label(&self, line: usize) -> Option<String> {
        for members in &self.plan.clusters {
            for (idx, start) in members.iter().enumerate() {
                if line >= *start && line < start + self.plan.window_lines {
                    return Some(format!(
                        "duplicate {}/{} — canonical at line {}",
                        idx + 1,
                        members.len(),
                        members[0] + 1
                    ));
                }
            }
        }
        None
    }

    /// Badge cycling: next member start line of the cluster containing
    /// `line`, wrapping around; repeated calls walk every occurrence.
    pub fn next_duplicate(&mut self, line: usize) -> Option<usize> {
        for (cluster_id, members) in self.plan.clusters.iter().enumerate() {
            let inside = members
                .iter()
                .any(|s| line >= *s && line < s + self.plan.window_lines);
            if !inside || members.len() < 2 {
                continue;
            }
            let current = members
                .iter()
                .position(|s| line >= *s && line < s + self.plan.window_lines)
                .unwrap_or(0);
            let cursor = self.cycle_cursor.entry(cluster_id).or_insert(current);
            *cursor = (*cursor + 1) % members.len();
            return Some(members[*cursor]);
        }
        None
    }
}

// ---------- 6. Place-by-meaning anchors: persistence + restore ----------

/// A place anchor persisted across sessions: file path + meaning
/// embedding + sequence identity, stored as JSON in
/// `.termed/decipher-anchors.json` via the live-input harness
/// (atomic rotated write; corrupt store quarantined, never clobbered).
#[derive(Debug, Clone, PartialEq)]
pub struct PersistedPlaceAnchor {
    pub path: String,
    pub line: usize,
    pub embedding: Vec<f32>,
    pub sequence: Option<(usize, usize)>,
    pub saved_unix: u64,
}

impl PersistedPlaceAnchor {
    pub fn from_anchor(path: &str, anchor: &PlaceAnchor, saved_unix: u64) -> Self {
        Self {
            path: path.to_string(),
            line: anchor.line,
            embedding: anchor.embedding.clone(),
            sequence: anchor.sequence,
            saved_unix,
        }
    }

    pub fn to_anchor(&self) -> PlaceAnchor {
        PlaceAnchor {
            line: self.line,
            embedding: self.embedding.clone(),
            sequence: self.sequence,
        }
    }

    fn to_json_value(&self) -> serde_json::Value {
        serde_json::json!({
            "path": self.path,
            "line": self.line,
            "embedding": self.embedding,
            "sequence": self.sequence.map(|(a, b)| vec![a, b]),
            "saved_unix": self.saved_unix,
        })
    }

    fn from_json_value(v: &serde_json::Value) -> Option<Self> {
        let path = v.get("path")?.as_str()?.to_string();
        let line = v.get("line")?.as_u64()? as usize;
        let embedding: Vec<f32> = v
            .get("embedding")?
            .as_array()?
            .iter()
            .filter_map(|x| x.as_f64().map(|f| f as f32))
            .collect();
        if embedding.is_empty() {
            return None;
        }
        let sequence = v
            .get("sequence")
            .and_then(|s| s.as_array())
            .and_then(|a| Some((a.first()?.as_u64()? as usize, a.get(1)?.as_u64()? as usize)));
        Some(Self {
            path,
            line,
            embedding,
            sequence,
            saved_unix: v.get("saved_unix").and_then(|x| x.as_u64()).unwrap_or(0),
        })
    }
}

/// Anchor collection keyed by path (one live anchor per file; saving a
/// new place in the same file replaces the old one).
#[derive(Debug, Clone, Default)]
pub struct AnchorStore {
    pub anchors: Vec<PersistedPlaceAnchor>,
}

pub const ANCHOR_STORE_FILE: &str = "decipher-anchors.json";

impl AnchorStore {
    pub fn upsert(&mut self, anchor: PersistedPlaceAnchor) {
        if let Some(slot) = self.anchors.iter_mut().find(|a| a.path == anchor.path) {
            *slot = anchor;
        } else {
            self.anchors.push(anchor);
        }
    }

    pub fn get(&self, path: &str) -> Option<&PersistedPlaceAnchor> {
        self.anchors.iter().find(|a| a.path == path)
    }

    pub fn remove(&mut self, path: &str) -> bool {
        let before = self.anchors.len();
        self.anchors.retain(|a| a.path != path);
        self.anchors.len() != before
    }

    pub fn to_json(&self) -> String {
        let values: Vec<serde_json::Value> =
            self.anchors.iter().map(|a| a.to_json_value()).collect();
        serde_json::Value::Array(values).to_string()
    }

    /// Parse store JSON; returns (store, malformed entry count) —
    /// malformed entries are counted and named by callers, not hidden.
    pub fn from_json(text: &str) -> Result<(Self, usize), String> {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("anchor store: {e}"))?;
        let array = value
            .as_array()
            .ok_or_else(|| "anchor store: top level is not an array".to_string())?;
        let mut store = Self::default();
        let mut malformed = 0usize;
        for entry in array {
            match PersistedPlaceAnchor::from_json_value(entry) {
                Some(anchor) => store.upsert(anchor),
                None => malformed += 1,
            }
        }
        Ok((store, malformed))
    }

    /// Persist under `<root>/.termed/` (atomic, rotated backups).
    pub fn save_to(&self, root: &std::path::Path) -> Result<bool, String> {
        let path = super::ai_live_harness::store_path(root, ANCHOR_STORE_FILE);
        super::ai_live_harness::atomic_write_rotated(&path, &self.to_json(), 2)
    }

    /// Load from `<root>/.termed/`. Absent file = empty store. A
    /// corrupt file is quarantined (evidence kept) and reported in
    /// the returned note instead of being silently overwritten.
    pub fn load_from(root: &std::path::Path) -> Result<(Self, Option<String>), String> {
        let path = super::ai_live_harness::store_path(root, ANCHOR_STORE_FILE);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Ok((Self::default(), None));
        };
        match Self::from_json(&text) {
            Ok((store, 0)) => Ok((store, None)),
            Ok((store, malformed)) => Ok((
                store,
                Some(format!(
                    "{malformed} malformed anchor entr(ies) in {} — counted, skipped",
                    path.display()
                )),
            )),
            Err(e) => {
                let quarantined = super::ai_live_harness::quarantine(&path)
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| "quarantine failed".to_string());
                Ok((
                    Self::default(),
                    Some(format!("{e}; corrupt store quarantined to {quarantined}")),
                ))
            }
        }
    }
}

/// Result of restoring an anchor into (possibly edited) text.
#[derive(Debug, Clone, PartialEq)]
pub struct RestoredAnchor {
    pub line: usize,
    /// Cosine between anchor embedding and the relocated window.
    pub similarity: f32,
    /// Signed drift from the saved line (edits above/below).
    pub moved_by: i64,
}

/// Relocate a persisted anchor in current text with its match quality,
/// so a surface can restore silently on a strong match and ask/warn
/// on a weak one instead of jumping blindly.
pub fn restore_anchor(text: &str, anchor: &PersistedPlaceAnchor) -> Option<RestoredAnchor> {
    let emb = window_embeddings(text, 8, None);
    let (window, similarity) = emb
        .iter()
        .enumerate()
        .map(|(i, e)| (i, cosine(e, &anchor.embedding)))
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))?;
    let line = (window * 8).min(text.lines().count().saturating_sub(1));
    Some(RestoredAnchor {
        line,
        similarity,
        moved_by: line as i64 - anchor.line as i64,
    })
}

/// Automatic restore on reload: load the store for `root`, find the
/// anchor for `path`, relocate it in the freshly loaded `text`.
/// Returns the restore plus any store-health note for the surface.
pub fn restore_anchor_on_reload(
    root: &std::path::Path,
    path: &str,
    text: &str,
) -> Result<(Option<RestoredAnchor>, Option<String>), String> {
    let (store, note) = AnchorStore::load_from(root)?;
    let restored = store.get(path).and_then(|a| restore_anchor(text, a));
    Ok((restored, note))
}

// ---------- 7. Focus tunnel: immersive dimming model ----------

/// Per-line focus-tunnel paint data: how far this line recedes from
/// the focused meaning-cluster. `recede` 0 = full contrast (same
/// meaning as focus), 1 = maximally dimmed; `opacity` is the
/// ready-to-paint multiplier derived from it.
#[derive(Debug, Clone, PartialEq)]
pub struct FocusLine {
    pub line: usize,
    pub cluster: usize,
    /// 1 - cosine(line window, focus window), 0..2.
    pub cluster_distance: f32,
    pub recede: f32,
    pub opacity: f32,
}

fn smoothstep01(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Focus-tunnel dimming from precomputed window embeddings (model
/// vectors welcome). Recede is a smoothstep falloff of semantic
/// distance from the focus window, linearly interpolated between
/// window centers so dimming grades across lines instead of stepping
/// at window boundaries. Same-cluster lines stay near full contrast.
pub fn focus_tunnel_dimming_from_embeddings(
    embeddings: &[Vec<f32>],
    total_lines: usize,
    focus_line: usize,
    window_lines: usize,
    strength: f32,
) -> Vec<FocusLine> {
    if embeddings.is_empty() || total_lines == 0 {
        return Vec::new();
    }
    let window = window_lines.max(1);
    let strength = strength.clamp(0.0, 1.0);
    let ids = cluster(embeddings, 0.55);
    let focus_window = (focus_line / window).min(embeddings.len() - 1);
    let focus_emb = &embeddings[focus_window];
    // Per-window distance + recede, then interpolate per line.
    let window_recede: Vec<(f32, f32)> = embeddings
        .iter()
        .map(|e| {
            let distance = 1.0 - cosine(e, focus_emb);
            // Cosine >= ~0.75 (distance <= 0.25) reads as same meaning:
            // no recede. Distance >= 1.0 (orthogonal/opposed): full.
            let recede = smoothstep01((distance - 0.25) / 0.75) * strength;
            (distance, recede)
        })
        .collect();
    (0..total_lines)
        .map(|line| {
            // Position in window-center coordinates for interpolation.
            let pos = (line as f32 + 0.5) / window as f32 - 0.5;
            let lo = pos.floor().max(0.0) as usize;
            let hi = (lo + 1).min(window_recede.len() - 1);
            let frac = (pos - lo as f32).clamp(0.0, 1.0);
            let lo = lo.min(window_recede.len() - 1);
            let distance = window_recede[lo].0 + (window_recede[hi].0 - window_recede[lo].0) * frac;
            let recede = window_recede[lo].1 + (window_recede[hi].1 - window_recede[lo].1) * frac;
            FocusLine {
                line,
                cluster: ids.get(line / window).copied().unwrap_or(0),
                cluster_distance: distance,
                recede,
                // Floor opacity so dimmed text stays legible, never gone.
                opacity: 1.0 - 0.85 * recede,
            }
        })
        .collect()
}

/// Focus-tunnel dimming straight from buffer text (feed-aware;
/// hashed fallback labeled through the returned source).
pub fn focus_tunnel_dimming(
    text: &str,
    focus_line: usize,
    settings: &DecipherSettings,
    feed: Option<&dyn EmbeddingFeed>,
) -> (Vec<FocusLine>, EmbeddingSource) {
    if !settings.enabled || !settings.focus_tunnel {
        return (Vec::new(), EmbeddingSource::HashedFallback);
    }
    let total_lines = text.lines().count();
    let (emb, source, _) = window_embeddings_with_feed(text, settings.window_lines, feed);
    (
        focus_tunnel_dimming_from_embeddings(
            &emb,
            total_lines,
            focus_line,
            settings.window_lines,
            settings.focus_strength,
        ),
        source,
    )
}

#[cfg(test)]
mod round40_tests {
    use super::*;
    use super::super::ai_decipher::*;

    fn rank2_rows() -> Vec<Vec<(usize, f32)>> {
        // A = 3 * u1 v1^T + 1 * u2 v2^T with disjoint supports, so the
        // spectrum is exactly (3, 1) up to power-iteration precision.
        // u1 = (1,1,0,0)/sqrt2, v1 = (1,0); u2 = (0,0,1,1)/sqrt2, v2 = (0,1)
        let s = 3.0f32 / std::f32::consts::SQRT_2;
        let t = 1.0f32 / std::f32::consts::SQRT_2;
        vec![vec![(0, s)], vec![(0, s)], vec![(1, t)], vec![(1, t)]]
    }

    #[test]
    fn cp_deflation_recovers_rank2_and_residual() {
        let rows = rank2_rows();
        let cp = cp_deflation(&rows, 2, 4, 1.0);
        assert_eq!(cp.rank(), 2);
        assert!((cp.sigmas[0] - 3.0).abs() < 0.05, "sigma0 {}", cp.sigmas[0]);
        assert!((cp.sigmas[1] - 1.0).abs() < 0.05, "sigma1 {}", cp.sigmas[1]);
        assert!(cp.residual_frobenius < 0.05);
        assert!(cp.captured_energy > 0.99);
        assert!((cp.reconstruct(0, 0) - rows[0][0].1).abs() < 0.05);
        // Energy target stops at rank 1 (9/10 of energy).
        let cp1 = cp_deflation(&rows, 2, 4, 0.85);
        assert_eq!(cp1.rank(), 1);
    }

    #[test]
    fn choose_rank_energy_and_knee() {
        let choice = choose_rank(&[10.0, 9.0, 1.0, 0.5, 0.4], 0.95, 5);
        assert_eq!(choice.rank, 2);
        assert!(choice.captured_energy > 0.95);
        assert!(choice.knee_rank >= 2 && choice.knee_rank <= 3);
        assert_eq!(choose_rank(&[], 0.9, 4).rank, 0);
    }

    #[test]
    fn tucker_and_tensor_train_reconstruct_low_rank() {
        // T[i,j,k] = a_i * b_j * c_k exactly (rank-1 every way).
        let a = [1.0f32, 2.0, 0.5];
        let b = [3.0f32, -1.0];
        let c = [2.0f32, 1.0];
        let mut t = SparseTensor::new([3, 2, 2]);
        for i in 0..3 {
            for j in 0..2 {
                for k in 0..2 {
                    t.push([i, j, k], a[i] * b[j] * c[k]);
                }
            }
        }
        let tucker = tucker_approximation(&t, [1, 1, 1]);
        assert!(
            tucker.residual_frobenius < 0.05,
            "{}",
            tucker.residual_frobenius
        );
        assert!((tucker.reconstruct([1, 0, 0]) - 12.0).abs() < 0.1);
        let tt = tensor_train_approximation(&t, 2);
        assert_eq!(tt.ranks, [1, 1]);
        assert!((tt.reconstruct([1, 0, 0]) - 12.0).abs() < 0.1);
        assert!((tt.reconstruct([2, 1, 1]) - (-0.5)).abs() < 0.1);
    }

    #[test]
    fn streaming_tensor_merges_prunes_decays() {
        let mut st = StreamingTensor::new([2, 2, 1]);
        st.add([0, 1, 0], 2.0);
        st.add([0, 1, 0], 1.0); // merges, no new nonzero
        st.add([5, 1, 0], 4.0); // grows dims
        assert_eq!(st.tensor.nnz(), 2);
        assert_eq!(st.tensor.dims[0], 6);
        assert!((st.frobenius() - 5.0).abs() < 1e-4); // sqrt(9+16)
        st.apply_batch(&[([0, 1, 0], -3.0), ([1, 0, 0], 0.001)]);
        assert_eq!(st.prune(0.01), 2); // zeroed entry + tiny entry
        assert_eq!(st.tensor.nnz(), 1);
        st.decay(0.5);
        assert!((st.frobenius() - 2.0).abs() < 1e-4);
        let (_u, _v, sigma) = st.dominant(None, 16);
        assert!(sigma > 0.0);
    }

    #[test]
    fn settings_round_trip_and_clamp() {
        let mut s = DecipherSettings::default();
        s.semantic_scroll = false;
        s.window_lines = 9999;
        s.match_threshold = 1.7;
        s.validate();
        assert_eq!(s.window_lines, 512);
        assert_eq!(s.match_threshold, 1.0);
        let back = DecipherSettings::from_json(&s.to_json()).unwrap();
        assert_eq!(back, s);
        assert!(DecipherSettings::from_json("not json").is_err());
        // Missing fields keep defaults.
        let partial = DecipherSettings::from_json("{\"enabled\":false}").unwrap();
        assert!(!partial.enabled);
        assert!(partial.semantic_scroll);
    }

    struct FailingFeed;
    impl EmbeddingFeed for FailingFeed {
        fn embed(&self, _texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
            Err("server down".to_string())
        }
        fn source_label(&self) -> &str {
            "bge test feed"
        }
    }

    #[test]
    fn feed_failure_falls_back_labeled() {
        let text = "retry backoff timeout\n".repeat(20);
        let (emb, source, label) = window_embeddings_with_feed(&text, 16, Some(&FailingFeed));
        assert!(!emb.is_empty());
        assert_eq!(source, EmbeddingSource::HashedFallback);
        assert!(label.contains("hashed") && label.contains("server down"));
        let (_, source2, _) = window_embeddings_with_feed(&text, 16, Some(&HashedEmbeddingFeed));
        // Hashed feed is still the fallback, never dressed as model.
        assert_eq!(source2, EmbeddingSource::HashedFallback);
    }

    #[test]
    fn cross_file_matches_span_files_only() {
        let shared = "retry backoff timeout handling with jitter and caps\n".repeat(16);
        let docs = vec![
            ("a.rs".to_string(), shared.clone()),
            ("b.rs".to_string(), shared),
            (
                "c.rs".to_string(),
                "zebra quantum xylophone jazz improvisation\n".repeat(16),
            ),
        ];
        let settings = DecipherSettings::default();
        let (matches, _, _) = cross_file_sequence_matches(&docs, &settings, None);
        assert!(matches
            .iter()
            .any(|m| m.file_a == "a.rs" && m.file_b == "b.rs"));
        assert!(matches.iter().all(|m| m.file_a != m.file_b));
        let mut off = settings.clone();
        off.cross_file_matching = false;
        assert!(cross_file_sequence_matches(&docs, &off, None).0.is_empty());
    }

    #[test]
    fn scroll_animation_lands_exactly_and_cancels() {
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
        let mut anim = ScrollAnimation::from_landing(&landing, 0);
        assert!(anim.is_running());
        let mid = anim.tick(0.05);
        assert!(mid > 0.0 && mid < 200.0);
        // One huge tick: landing guarantee, exact target, settled.
        assert_eq!(anim.tick(100.0), 200.0);
        assert_eq!(anim.state, ScrollAnimState::Settled);
        assert_eq!(anim.tick(1.0), 200.0);
        // Cancel freezes mid-flight.
        let mut anim2 = ScrollAnimation::new(0.0, 500.0, 1.0);
        let frozen = anim2.tick(0.1);
        assert_eq!(anim2.cancel(), frozen);
        assert_eq!(anim2.tick(1.0), frozen);
        assert_eq!(anim2.state, ScrollAnimState::Cancelled);
    }

    #[test]
    fn silhouette_scheduler_viewport_first_no_blank() {
        let text = (0..100)
            .map(|i| format!("line {i} with some content here"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut sched = SilhouetteScheduler::new(&text, 80, 10);
        assert_eq!(sched.region_count(), 10);
        // No-blank: skeleton exists for every line before any resolve.
        assert!(sched.skeleton_for_line(0).is_some());
        assert!(sched.skeleton_for_line(99).is_some());
        assert_eq!(sched.line_state(80), Some(RegionState::Skeleton));
        let batch = sched.next_batch(2);
        assert!(batch.contains(&8), "viewport region first: {batch:?}");
        assert_eq!(sched.line_state(80), Some(RegionState::Sharpening));
        sched.mark_resolved(8);
        assert_eq!(sched.line_state(85), Some(RegionState::Resolved));
        assert!(sched.lines[85].resolved);
        // Failed sharpening returns to the queue.
        let other = batch.iter().copied().find(|r| *r != 8).unwrap();
        sched.mark_failed(other);
        assert!(sched.priority_order().contains(&other));
        while !sched.is_complete() {
            for region in sched.next_batch(3) {
                sched.mark_resolved(region);
            }
        }
        assert_eq!(sched.resolved_fraction(), 1.0);
    }

    #[test]
    fn duplicate_fold_plan_apply_expand_cycle() {
        let block = "retry backoff timeout handling with jitter caps\n".repeat(16);
        let other = "zebra quantum xylophone jazz improvisation solo\n".repeat(16);
        let text = format!("{block}{other}{block}");
        let settings = DecipherSettings::default();
        let plan = plan_duplicate_folds(&text, &settings, None);
        assert_eq!(plan.total_lines, 48);
        assert!(!plan.folds.is_empty(), "duplicate block must fold");
        let mut applied = AppliedFolds::apply(plan);
        let fold_start = applied.plan.folds[0].start_line;
        assert!(applied.is_folded(fold_start));
        assert!(applied.hidden_lines() >= 16);
        assert!(applied.visible_line_count() < 48);
        let badge = applied.badge_label(fold_start).expect("badge");
        assert!(badge.contains("duplicate"));
        // Cycle walks to another occurrence.
        let next = applied.next_duplicate(fold_start).expect("cycle");
        assert_ne!(next, fold_start);
        // Expand in place restores visibility.
        applied.expand(0);
        assert!(!applied.is_folded(fold_start));
        applied.expand_all();
        assert_eq!(applied.hidden_lines(), 0);
    }

    #[test]
    fn anchor_store_persists_and_restores_after_edit() {
        let dir = std::env::temp_dir().join(format!(
            "termed-decipher-anchors-{}",
            super::super::ai_live_harness::now_unix()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let text = "alpha section about retry backoff timeout\n".repeat(24)
            + &"omega section about zebra quantum jazz\n".repeat(24);
        let anchor = place_anchor(&text, 4);
        let mut store = AnchorStore::default();
        store.upsert(PersistedPlaceAnchor::from_anchor("src/a.rs", &anchor, 42));
        assert!(store.save_to(&dir).unwrap());
        // Reload from disk (new session) and restore into edited text:
        // 16 new lines prepended, anchor should relocate near line 20.
        let edited = "brand new header line inserted at top\n".repeat(16) + &text;
        let (restored, note) = restore_anchor_on_reload(&dir, "src/a.rs", &edited).unwrap();
        assert!(note.is_none());
        let restored = restored.expect("anchor restored");
        assert!(restored.similarity > 0.5, "sim {}", restored.similarity);
        assert!(restored.moved_by > 0, "moved {}", restored.moved_by);
        // JSON round-trip + malformed counting.
        let (back, malformed) = AnchorStore::from_json(&store.to_json()).unwrap();
        assert_eq!(malformed, 0);
        assert_eq!(back.get("src/a.rs").unwrap().saved_unix, 42);
        let (_, malformed2) = AnchorStore::from_json("[{\"path\":1},{\"nope\":true}]").unwrap();
        assert_eq!(malformed2, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn focus_tunnel_recedes_by_cluster_distance() {
        let focus = "retry backoff timeout handling jitter caps\n".repeat(16);
        let far = "zebra quantum xylophone jazz improvisation\n".repeat(16);
        let text = format!("{focus}{far}");
        let settings = DecipherSettings::default();
        let (lines, source) = focus_tunnel_dimming(&text, 0, &settings, None);
        assert_eq!(source, EmbeddingSource::HashedFallback);
        assert_eq!(lines.len(), 32);
        // Focus window: full contrast. Far window: receded + dimmer.
        assert!(lines[0].recede < 0.05, "focus recede {}", lines[0].recede);
        assert!(lines[31].recede > lines[0].recede + 0.2);
        assert!(lines[31].opacity < lines[0].opacity);
        assert!(lines[31].opacity >= 0.15, "legibility floor");
        // Smooth falloff: no single-line cliff bigger than the total.
        let max_step = lines
            .windows(2)
            .map(|w| (w[1].recede - w[0].recede).abs())
            .fold(0f32, f32::max);
        assert!(max_step < 0.5, "step {max_step}");
        // Toggle off = no dimming data.
        let mut off = settings.clone();
        off.focus_tunnel = false;
        assert!(focus_tunnel_dimming(&text, 0, &off, None).0.is_empty());
    }
}
