//! AV-39 — Mixed-Precision Bit Planner (per-layer allocation).
//!
//! On-device inference in 2026 converged on a lesson: uniform
//! precision wastes the budget. 4-bit deployment, KV-cache pressure
//! and 1.58-bit native models [1](https://v-chandra.github.io/on-device-llms/)
//! all point the same way — spend bits where sensitivity is high,
//! starve layers that tolerate it. This planner allocates a bit
//! ladder (e.g. 16→8→4→2) per layer under a memory budget and a
//! quality-loss budget: greedy downgrades in order of cheapest
//! quality-per-megabyte-saved, quality budget treated as hard,
//! memory as best-effort. It is the allocation brain a termed local
//! server consults before quantising an ONNX/GGUF load for a phone.
//!
//! This is **not** model routing (in flight): routing picks the
//! model; this plan decides the precision of every layer inside it.

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub name: String,
    /// Parameters in millions.
    pub params_m: f64,
    /// Quality lost per ladder step down (same unit as the budget).
    pub sensitivity: f32,
}

impl Layer {
    pub fn new(name: impl Into<String>, params_m: f64, sensitivity: f32) -> Self {
        Self {
            name: name.into(),
            params_m: params_m.max(0.0),
            sensitivity: sensitivity.max(0.0),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BitPlan {
    /// (layer, bits) in input order.
    pub bits: Vec<(String, u32)>,
    /// Estimated weight memory: sum(params_m × bits / 8) MB.
    pub memory_mb: f64,
    pub quality_loss: f32,
}

fn layer_memory_mb(params_m: f64, bits: u32) -> f64 {
    params_m * bits as f64 / 8.0
}

/// Plan precisions from `ladder` (descending, e.g. `[16, 8, 4, 2]`).
/// Starts at the top rung and downgrades greedily — cheapest
/// quality-cost per MB saved first — until the memory budget is met
/// or the quality budget forbids further downgrades.
pub fn plan(
    layers: &[Layer],
    ladder: &[u32],
    memory_budget_mb: f64,
    quality_budget: f32,
) -> BitPlan {
    if layers.is_empty() || ladder.is_empty() {
        return BitPlan {
            bits: layers
                .iter()
                .map(|l| (l.name.clone(), ladder.first().copied().unwrap_or(16)))
                .collect(),
            memory_mb: 0.0,
            quality_loss: 0.0,
        };
    }
    // rung index per layer (0 = highest precision).
    let mut rung: Vec<usize> = vec![0; layers.len()];
    let memory_of = |rung: &[usize]| -> f64 {
        layers
            .iter()
            .zip(rung.iter())
            .map(|(layer, &r)| layer_memory_mb(layer.params_m, ladder[r]))
            .sum()
    };
    let mut quality_loss = 0.0f32;

    loop {
        if memory_of(&rung) <= memory_budget_mb {
            break;
        }
        // Cheapest next downgrade: quality cost per MB saved.
        let mut best: Option<(f32, usize)> = None;
        for (i, layer) in layers.iter().enumerate() {
            if rung[i] + 1 >= ladder.len() {
                continue;
            }
            let saved = layer_memory_mb(layer.params_m, ladder[rung[i]])
                - layer_memory_mb(layer.params_m, ladder[rung[i] + 1]);
            if saved <= 0.0 {
                continue;
            }
            let cost = layer.sensitivity;
            if quality_loss + cost > quality_budget {
                continue;
            }
            let ratio = cost / saved as f32;
            let better = match &best {
                None => true,
                Some((best_ratio, _)) => ratio < *best_ratio,
            };
            if better {
                best = Some((ratio, i));
            }
        }
        match best {
            Some((_, i)) => {
                rung[i] += 1;
                quality_loss += layers[i].sensitivity;
            }
            None => break, // quality budget exhausted: best effort
        }
    }

    BitPlan {
        bits: layers
            .iter()
            .zip(rung.iter())
            .map(|(layer, &r)| (layer.name.clone(), ladder[r]))
            .collect(),
        memory_mb: memory_of(&rung),
        quality_loss,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layers() -> Vec<Layer> {
        vec![
            Layer::new("embed", 100.0, 0.9), // sensitive: keep precise
            Layer::new("mlp", 400.0, 0.1),   // tolerant: starve first
            Layer::new("attn", 200.0, 0.4),
        ]
    }

    #[test]
    fn tolerant_layers_downgrade_first() {
        // Top rung memory: (100+400+200)*16/8 = 1400 MB. Budget 900.
        let plan = plan(&layers(), &[16, 8, 4], 900.0, 10.0);
        let bits: std::collections::BTreeMap<&str, u32> = plan
            .bits
            .iter()
            .map(|(name, bits)| (name.as_str(), *bits))
            .collect();
        assert_eq!(bits["embed"], 16); // most sensitive untouched
        assert!(bits["mlp"] < 16); // tolerant layer paid the budget
        assert!(plan.memory_mb <= 900.0);
    }

    #[test]
    fn memory_math_matches_the_formula() {
        let plan = plan(&layers(), &[16], 1e9, 0.0);
        assert!((plan.memory_mb - 1400.0).abs() < 1e-6);
        assert_eq!(plan.quality_loss, 0.0);
    }

    #[test]
    fn quality_budget_is_hard_even_if_memory_misses() {
        // Tiny quality budget: almost no downgrades allowed.
        let plan = plan(&layers(), &[16, 8, 4], 100.0, 0.15);
        assert!(plan.quality_loss <= 0.15 + 1e-6);
        assert!(plan.memory_mb > 100.0); // budget missed rather than quality blown
    }

    #[test]
    fn generous_budget_keeps_everything_top_rung() {
        let plan = plan(&layers(), &[16, 8, 4], 5000.0, 0.0);
        assert!(plan.bits.iter().all(|(_, bits)| *bits == 16));
    }
}
