//! AV-12 — Tech-Debt Interest Accrual (the debt clock).
//!
//! Every shortcut in a codebase charges interest: the longer a known
//! wart lives, the more it costs in confusion, workaround and breakage
//! risk. Debt items therefore *accrue* — principal compounds daily at
//! a rate set by kind and severity, repayments pay it down — and the
//! portfolio report ranks items by accrued interest, answering "what
//! is the most expensive thing we keep not fixing?" at a glance. The
//! editor surfaces the total as a quiet debt clock.
//!
//! This is **not** evaluation: nothing is scored for correctness.
//! Debt is a temporal, financial lens over known imperfections.

#[derive(Clone, Debug, PartialEq)]
pub struct DebtItem {
    pub id: String,
    /// Original principal, in abstract points.
    pub principal: f32,
    /// Daily compound rate, e.g. 0.01 = 1%/day.
    pub daily_rate: f32,
    pub age_days: u64,
    pub repaid: f32,
}

impl DebtItem {
    pub fn new(
        id: impl Into<String>,
        principal: f32,
        daily_rate: f32,
        age_days: u64,
    ) -> Self {
        Self {
            id: id.into(),
            principal: principal.max(0.0),
            daily_rate: daily_rate.max(0.0),
            age_days,
            repaid: 0.0,
        }
    }

    /// What is owed now: compounded principal minus repayments,
    /// floored at zero.
    pub fn balance(&self) -> f32 {
        let grown = self.principal * (1.0 + self.daily_rate).powf(self.age_days as f32);
        (grown - self.repaid).max(0.0)
    }

    /// The interest portion only (growth beyond unpaid principal).
    pub fn interest(&self) -> f32 {
        let unpaid_principal = (self.principal - self.repaid).max(0.0);
        (self.balance() - unpaid_principal).max(0.0)
    }

    /// Record a repayment.
    pub fn repay(&mut self, amount: f32) {
        self.repaid += amount.max(0.0);
    }
}

/// Days until an item's balance doubles at `daily_rate`
/// (∞ when the rate is zero).
pub fn days_to_double(daily_rate: f32) -> f32 {
    if daily_rate <= 0.0 {
        return f32::INFINITY;
    }
    (2.0f32).ln() / (1.0 + daily_rate).ln()
}

#[derive(Clone, Debug, PartialEq)]
pub struct DebtReport {
    pub total_balance: f32,
    pub total_interest: f32,
    /// Items sorted by accrued interest, worst first.
    pub items: Vec<DebtItem>,
}

/// Portfolio view: totals plus items ranked by interest burden.
pub fn report(items: &[DebtItem]) -> DebtReport {
    let mut sorted = items.to_vec();
    sorted.sort_by(|a, b| {
        b.interest()
            .partial_cmp(&a.interest())
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.id.cmp(&b.id))
    });
    DebtReport {
        total_balance: items.iter().map(|i| i.balance()).sum(),
        total_interest: items.iter().map(|i| i.interest()).sum(),
        items: sorted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn principal_compounds_daily() {
        let item = DebtItem::new("skip-tests", 100.0, 0.02, 30);
        // 100 * 1.02^30 ≈ 181.14
        assert!((item.balance() - 181.14).abs() < 0.5);
        assert!((item.interest() - 81.14).abs() < 0.5);
    }

    #[test]
    fn repayment_floors_balance_at_zero() {
        let mut item = DebtItem::new("old-hack", 10.0, 0.01, 5);
        item.repay(1_000.0);
        assert_eq!(item.balance(), 0.0);
        assert_eq!(item.interest(), 0.0);
    }

    #[test]
    fn report_ranks_worst_interest_first() {
        let young = DebtItem::new("young", 100.0, 0.01, 2);
        let old = DebtItem::new("old", 50.0, 0.05, 90);
        let report = report(&[young, old]);
        assert_eq!(report.items[0].id, "old");
        assert!(report.total_interest > report.items[0].interest());
    }

    #[test]
    fn doubling_time_matches_rate() {
        // 1%/day doubles in ~69.7 days; 0% never doubles.
        assert!((days_to_double(0.01) - 69.66).abs() < 0.2);
        assert_eq!(days_to_double(0.0), f32::INFINITY);
    }
}
