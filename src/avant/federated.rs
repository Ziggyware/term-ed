//! AV-40 — Federated Exchange with a zCDP Accountant.
//!
//! termed devices (phone, desktop, the machine in the lab) could
//! share what they learn — skill statistics, error tallies, gradient
//! sketches — without sharing raw traces. Differential privacy is
//! the contract that makes that safe, and contracts need accounting:
//! this module is a zero-concentrated DP (zCDP) accountant. Each
//! release spends ρ = Δ²/(2σ²) of a total budget (composition is
//! additive in ρ — the accountant refuses overspend instead of
//! silently going negative), and `epsilon(delta)` converts the
//! spend to the familiar (ε, δ) guarantee via
//! `ε = ρ + 2·sqrt(ρ·ln(1/δ))`. Release helpers clip contributions
//! (bounded sensitivity) before adding Laplace/Gaussian noise with
//! host-supplied randomness — the accounting is pure, the entropy
//! stays the host's.
//!
//! This is **not** redaction (in flight): redaction removes known
//! secrets; DP bounds what any output can reveal, secrets included.

#[derive(Clone, Debug, PartialEq)]
pub struct ZcdpAccountant {
    budget_rho: f64,
    spent_rho: f64,
}

impl ZcdpAccountant {
    pub fn new(budget_rho: f64) -> Self {
        Self {
            budget_rho: budget_rho.max(0.0),
            spent_rho: 0.0,
        }
    }

    pub fn spent(&self) -> f64 {
        self.spent_rho
    }

    pub fn remaining(&self) -> f64 {
        (self.budget_rho - self.spent_rho).max(0.0)
    }

    /// Spend `rho` if the budget affords it; atomic (no partial).
    pub fn spend(&mut self, rho: f64) -> bool {
        if rho < 0.0 || self.spent_rho + rho > self.budget_rho {
            return false;
        }
        self.spent_rho += rho;
        true
    }

    /// (ε, δ) equivalent of the current spend. Invalid δ → ∞.
    pub fn epsilon(&self, delta: f64) -> f64 {
        if !(delta > 0.0 && delta < 1.0) {
            return f64::INFINITY;
        }
        self.spent_rho + 2.0 * (self.spent_rho * (1.0 / delta).ln()).sqrt()
    }

    /// Gaussian σ achieving ρ-zCDP at this sensitivity: σ =
    /// Δ / sqrt(2ρ). ρ ≤ 0 → ∞ (no finite noise buys zero budget).
    pub fn sigma_for(sensitivity: f64, rho: f64) -> f64 {
        if rho <= 0.0 {
            return f64::INFINITY;
        }
        sensitivity.abs() / (2.0 * rho).sqrt()
    }
}

/// Clip one contribution to [−clip, +clip] (bounded sensitivity).
pub fn clip_value(value: f64, clip: f64) -> f64 {
    value.clamp(-clip.abs(), clip.abs())
}

/// Inverse-CDF Laplace noise from a uniform sample in (0, 1).
/// Host supplies entropy; endpoints are clamped inside.
pub fn laplace_noise(uniform: f64, scale: f64) -> f64 {
    let u = uniform.clamp(1e-12, 1.0 - 1e-12);
    if u < 0.5 {
        scale * (2.0 * u).ln()
    } else {
        -scale * (2.0 * (1.0 - u)).ln()
    }
}

/// Gaussian noise from a host-supplied standard normal sample.
pub fn gaussian_noise(standard_normal: f64, sigma: f64) -> f64 {
    standard_normal * sigma
}

/// Canonical DP aggregate: clipped sum + Gaussian noise. The
/// accounting twin is `sigma_for(sensitivity = 2·clip, rho)` —
/// replacing one clipped value changes the sum by at most 2·clip.
pub fn release_sum(values: &[f64], clip: f64, sigma: f64, standard_normal: f64) -> f64 {
    let clipped_sum: f64 = values.iter().map(|v| clip_value(*v, clip)).sum();
    clipped_sum + gaussian_noise(standard_normal, sigma)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_refuses_overspend_atomically() {
        let mut accountant = ZcdpAccountant::new(1.0);
        assert!(accountant.spend(0.4));
        assert!(accountant.spend(0.6));
        assert!(!accountant.spend(0.1));
        assert!((accountant.spent() - 1.0).abs() < 1e-12);
        assert_eq!(accountant.remaining(), 0.0);
    }

    #[test]
    fn epsilon_grows_with_spend_and_safeguards_delta() {
        let mut accountant = ZcdpAccountant::new(10.0);
        let eps0 = accountant.epsilon(1e-6);
        assert!(accountant.spend(0.5));
        let eps1 = accountant.epsilon(1e-6);
        // rho=0.5: eps = 0.5 + 2*sqrt(0.5 * ln(1e6)) ≈ 0.5 + 5.26 = 5.76
        assert!((eps1 - 5.76).abs() < 0.05, "eps1={eps1}");
        assert!(eps1 > eps0);
        assert_eq!(accountant.epsilon(0.0), f64::INFINITY);
        assert_eq!(accountant.epsilon(1.5), f64::INFINITY);
    }

    #[test]
    fn sigma_matches_the_zcdp_relation() {
        // Δ=1, ρ=0.5 -> σ = 1/sqrt(1) = 1.
        assert!((ZcdpAccountant::sigma_for(1.0, 0.5) - 1.0).abs() < 1e-12);
        // Δ=2, ρ=2 -> σ = 2/sqrt(4) = 1.
        assert!((ZcdpAccountant::sigma_for(2.0, 2.0) - 1.0).abs() < 1e-12);
        assert_eq!(ZcdpAccountant::sigma_for(1.0, 0.0), f64::INFINITY);
    }

    #[test]
    fn clipping_bounds_contributions() {
        assert_eq!(clip_value(100.0, 3.0), 3.0);
        assert_eq!(clip_value(-100.0, 3.0), -3.0);
        assert_eq!(clip_value(2.0, 3.0), 2.0);
    }

    #[test]
    fn laplace_noise_is_centred_and_signed_by_quantile() {
        assert!((laplace_noise(0.5, 2.0)).abs() < 1e-9);
        assert!(laplace_noise(0.75, 1.0) > 0.0);
        assert!(laplace_noise(0.25, 1.0) < 0.0);
        // Median of |noise| at scale b is b*ln2 ≈ 0.693b.
        assert!((laplace_noise(0.75, 1.0) - std::f64::consts::LN_2).abs() < 1e-9);
    }

    #[test]
    fn release_sum_clips_then_noises() {
        // z=0 isolates the clipped sum: 3 + (-3) + 1 = 1.
        let released = release_sum(&[100.0, -100.0, 1.0], 3.0, 5.0, 0.0);
        assert!((released - 1.0).abs() < 1e-12);
    }
}
