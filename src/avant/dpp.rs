//! AV-34 — Determinantal Point Process Selection (quality × diversity).
//!
//! Greedy top-k by score picks near-duplicates (the same test ten
//! ways, the same patch three ways). A DPP picks a *set* jointly:
//! items have quality weights and feature vectors, the kernel
//! `L[i][j] = q_i · q_j · cos(f_i, f_j)` encodes similarity, and
//! sets containing near-duplicates have determinant ≈ 0. Greedy MAP
//! selection — repeatedly add the item maximising the determinant
//! of the chosen kernel — yields high-quality sets that are also
//! mutually diverse. Uses: diverse test selection, diverse patch
//! candidates for AV-01-style tournaments, diverse review queues.
//!
//! This is **not** the serendipity engine (AV-10): serendipity
//! scores items independently with exposure decay; DPP reasons
//! about the set's joint determinant.

fn cosine(a: &[f32], b: &[f32]) -> f64 {
    let dot: f64 = a
        .iter()
        .zip(b.iter())
        .map(|(x, y)| (*x as f64) * (*y as f64))
        .sum();
    let na: f64 = a.iter().map(|x| (*x as f64).powi(2)).sum::<f64>().sqrt();
    let nb: f64 = b.iter().map(|x| (*x as f64).powi(2)).sum::<f64>().sqrt();
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na * nb)
    }
}

/// Determinant via Gaussian elimination with partial pivoting.
/// Empty matrix determinant is 1 by convention (the DPP base case).
fn determinant(matrix: &[Vec<f64>]) -> f64 {
    let n = matrix.len();
    if n == 0 {
        return 1.0;
    }
    let mut a = matrix.to_vec();
    let mut det = 1.0f64;
    for col in 0..n {
        let pivot = (col..n)
            .max_by(|&r1, &r2| {
                a[r1][col]
                    .abs()
                    .partial_cmp(&a[r2][col].abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap();
        if a[pivot][col].abs() < 1e-12 {
            return 0.0;
        }
        if pivot != col {
            a.swap(pivot, col);
            det = -det;
        }
        let pivot_value = a[col][col];
        det *= pivot_value;
        for row in (col + 1)..n {
            let factor = a[row][col] / pivot_value;
            if factor != 0.0 {
                let (head, tail) = a.split_at_mut(row);
                for (dst, src) in tail[0][col..].iter_mut().zip(&head[col][col..]) {
                    *dst -= factor * src;
                }
            }
        }
    }
    det
}

fn subkernel(indices: &[usize], qualities: &[f32], features: &[Vec<f32>]) -> Vec<Vec<f64>> {
    indices
        .iter()
        .map(|&i| {
            indices
                .iter()
                .map(|&j| {
                    let sim = if i == j {
                        1.0
                    } else {
                        cosine(&features[i], &features[j])
                    };
                    (qualities[i] as f64) * (qualities[j] as f64) * sim
                })
                .collect()
        })
        .collect()
}

/// Greedy MAP-DPP: up to `k` indices maximising the kernel
/// determinant, in selection order. Stops early when every
/// remaining candidate's determinant has collapsed to ~0 (the
/// remainder are redundant).
pub fn greedy_dpp(qualities: &[f32], features: &[Vec<f32>], k: usize) -> Vec<usize> {
    let n = qualities.len().min(features.len());
    let mut selected: Vec<usize> = Vec::new();
    while selected.len() < k && selected.len() < n {
        let mut best: Option<(usize, f64)> = None;
        for candidate in 0..n {
            if selected.contains(&candidate) {
                continue;
            }
            let mut trial = selected.clone();
            trial.push(candidate);
            let det = determinant(&subkernel(&trial, qualities, features));
            let better = match &best {
                None => true,
                Some((_, best_det)) => det > *best_det,
            };
            if better {
                best = Some((candidate, det));
            }
        }
        match best {
            // MAP-DPP for fixed k maximises the determinant itself;
            // qualities below 1 legitimately shrink it, so the stop
            // rule is non-positive determinant (pure redundancy).
            Some((candidate, det)) if det > 1e-12 => {
                selected.push(candidate);
                let _ = det;
            }
            _ => break,
        }
    }
    selected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicates_lose_to_diverse_alternatives() {
        let qualities = vec![1.0, 0.99, 0.9];
        let features = vec![
            vec![1.0, 0.0],
            vec![1.0, 0.0], // near-duplicate of item 0
            vec![0.0, 1.0], // orthogonal
        ];
        let picked = greedy_dpp(&qualities, &features, 2);
        assert_eq!(picked[0], 0); // highest quality first
        assert_eq!(picked[1], 2); // duplicate skipped for diversity
    }

    #[test]
    fn zero_k_and_empty_inputs_are_safe() {
        assert!(greedy_dpp(&[1.0], &[vec![1.0]], 0).is_empty());
        assert!(greedy_dpp(&[], &[], 3).is_empty());
    }

    #[test]
    fn fully_redundant_pool_stops_early() {
        // Identical features and equal quality: after the first pick
        // every determinant collapses to ~0, so selection stops.
        let qualities = vec![1.0, 1.0, 1.0];
        let features = vec![vec![1.0, 0.0], vec![1.0, 0.0], vec![1.0, 0.0]];
        let picked = greedy_dpp(&qualities, &features, 3);
        assert_eq!(picked.len(), 1);
    }
}
