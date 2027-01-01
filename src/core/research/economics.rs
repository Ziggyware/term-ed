//! Run economics, provider-usage ledger, and budget forecast (UE-383).
#[allow(unused_imports)]
use super::*;

// ---------- Evaluation: cost per accepted result ----------

#[derive(Clone, Debug, Default)]
pub struct RunEconomics {
    pub attempts: u32,
    pub accepted: u32,
    pub tokens: u64,
    pub cost_usd: f64,
    pub human_review_minutes: f64,
    pub false_accepts: u32,
    pub false_rejects: u32,
}

impl RunEconomics {
    pub fn cost_per_accepted(&self) -> Option<f64> {
        (self.accepted > 0).then(|| self.cost_usd / self.accepted as f64)
    }

    pub fn report(&self) -> String {
        format!(
            "attempts {} · accepted {} · tokens {} · cost ${:.2} · cost/accepted {} · review {:.1}min · false-accept {} · false-reject {}",
            self.attempts,
            self.accepted,
            self.tokens,
            self.cost_usd,
            self.cost_per_accepted()
                .map(|c| format!("${c:.2}"))
                .unwrap_or_else(|| "n/a".into()),
            self.human_review_minutes,
            self.false_accepts,
            self.false_rejects
        )
    }
}


impl RunEconomics {
    pub fn record_turn(&mut self, tokens: u64, cost_usd: f64, accepted: bool) {
        self.attempts += 1;
        self.tokens += tokens;
        self.cost_usd += cost_usd;
        if accepted {
            self.accepted += 1;
        }
    }
}

/// FNV-1a content hash: patch identity for oscillation detection and
/// claim revisions. Not cryptographic; identity only.
pub fn content_hash(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

pub fn revision_of(text: &str) -> String {
    format!("{:08x}", content_hash(text) & 0xffff_ffff)
}


impl RunEconomics {
    /// Record one attempt's spend. Pair with exactly one of
    /// `record_accepted` / `record_rejected` when the outcome lands.
    /// Negative or non-finite costs are ignored rather than allowed
    /// to poison the cost-per-accepted ledger.
    pub fn record_attempt(&mut self, tokens: u64, cost_usd: f64) {
        self.attempts += 1;
        self.tokens += tokens;
        if cost_usd.is_finite() && cost_usd > 0.0 {
            self.cost_usd += cost_usd;
        }
    }

    /// Record a human-accepted result and the review time it cost.
    pub fn record_accepted(&mut self, review_minutes: f64) {
        self.accepted += 1;
        if review_minutes.is_finite() && review_minutes > 0.0 {
            self.human_review_minutes += review_minutes;
        }
    }

    /// Record a rejected result. `false_reject` marks a rejection
    /// later judged wrong (the work was actually acceptable) — the
    /// false-rejection side of the evaluation ledger.
    pub fn record_rejected(&mut self, false_reject: bool) {
        if false_reject {
            self.false_rejects += 1;
        }
    }
}


// ---------- UE-383: provider-usage ingestion + budget forecast ----------

#[derive(Clone, Debug)]
pub struct ProviderUsageEvent {
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
    pub latency_ms: u64,
    /// Whether this call's output was accepted (human or verifier).
    pub accepted: bool,
}

impl ProviderUsageEvent {
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens + self.output_tokens
    }

    pub(super) fn sanitized_cost(&self) -> f64 {
        if self.cost_usd.is_finite() && self.cost_usd > 0.0 {
            self.cost_usd
        } else {
            0.0
        }
    }
}

#[derive(Clone, Debug)]
pub struct ModelUsageRollup {
    pub model: String,
    pub events: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
    pub accepted: u32,
    pub avg_latency_ms: f64,
    pub acceptance_rate: f64,
    pub cost_per_accepted: Option<f64>,
}

impl ModelUsageRollup {
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens + self.output_tokens
    }
}

#[derive(Clone, Debug)]
pub struct BudgetForecast {
    pub budget_usd: f64,
    pub spent_usd: f64,
    pub remaining_usd: f64,
    pub burn_per_event_usd: f64,
    pub burn_per_accepted_usd: Option<f64>,
    /// Events the remaining budget buys at the observed burn rate.
    pub projected_events_remaining: Option<f64>,
    /// Accepted results the remaining budget buys at observed rates.
    pub projected_accepted_remaining: Option<f64>,
    /// Projected total spend if `planned_events` more calls run.
    pub projected_total_usd: f64,
    pub over_budget_by_usd: f64,
}

impl BudgetForecast {
    pub fn lines(&self) -> Vec<String> {
        vec![
            format!(
                "budget forecast: spent ${:.2} of ${:.2} · remaining ${:.2} · burn ${:.4}/event",
                self.spent_usd, self.budget_usd, self.remaining_usd, self.burn_per_event_usd
            ),
            format!(
                "  projected events remaining: {} · projected accepted remaining: {}",
                self.projected_events_remaining
                    .map(|n| format!("{n:.1}"))
                    .unwrap_or_else(|| "n/a".into()),
                self.projected_accepted_remaining
                    .map(|n| format!("{n:.1}"))
                    .unwrap_or_else(|| "n/a".into())
            ),
            format!(
                "  projected total at planned volume: ${:.2} · over budget by ${:.2}",
                self.projected_total_usd, self.over_budget_by_usd
            ),
        ]
    }

    pub fn report(&self) -> String {
        self.lines().join("\n")
    }
}

/// Append-only provider usage ledger. Feeds `RunEconomics` exactly
/// once per event (ingestion is watermarked, never double-counted)
/// and answers per-model cost-per-accepted plus budget burn.
#[derive(Clone, Debug, Default)]
pub struct UsageLedger {
    pub(super) events: Vec<ProviderUsageEvent>,
    pub(super) ingested: usize,
}

impl UsageLedger {
    pub fn record(&mut self, event: ProviderUsageEvent) {
        // Bounded memory, oldest first; the ingestion watermark moves
        // with eviction so already-ingested events are never re-fed.
        const MAX_EVENTS: usize = 4096;
        if self.events.len() >= MAX_EVENTS {
            self.events.remove(0);
            self.ingested = self.ingested.saturating_sub(1);
        }
        self.events.push(event);
    }

    pub fn record_usage(
        &mut self,
        model: impl Into<String>,
        input_tokens: u64,
        output_tokens: u64,
        cost_usd: f64,
        latency_ms: u64,
        accepted: bool,
    ) {
        self.record(ProviderUsageEvent {
            model: model.into(),
            input_tokens,
            output_tokens,
            cost_usd,
            latency_ms,
            accepted,
        });
    }

    pub fn events(&self) -> &[ProviderUsageEvent] {
        &self.events
    }

    pub fn total_cost_usd(&self) -> f64 {
        self.events.iter().map(|e| e.sanitized_cost()).sum()
    }

    pub fn total_tokens(&self) -> u64 {
        self.events.iter().map(|e| e.total_tokens()).sum()
    }

    pub fn accepted_count(&self) -> u32 {
        self.events.iter().filter(|e| e.accepted).count() as u32
    }

    /// Per-model rollup, highest spend first (name breaks ties, so
    /// rendering is deterministic).
    pub fn rollups(&self) -> Vec<ModelUsageRollup> {
        let mut models: Vec<String> = Vec::new();
        for event in &self.events {
            if !models.contains(&event.model) {
                models.push(event.model.clone());
            }
        }
        let mut rollups: Vec<ModelUsageRollup> = models
            .into_iter()
            .map(|model| {
                let mine: Vec<&ProviderUsageEvent> =
                    self.events.iter().filter(|e| e.model == model).collect();
                let events = mine.len() as u32;
                let accepted = mine.iter().filter(|e| e.accepted).count() as u32;
                let cost_usd: f64 = mine.iter().map(|e| e.sanitized_cost()).sum();
                ModelUsageRollup {
                    model,
                    events,
                    input_tokens: mine.iter().map(|e| e.input_tokens).sum(),
                    output_tokens: mine.iter().map(|e| e.output_tokens).sum(),
                    cost_usd,
                    accepted,
                    avg_latency_ms: if events > 0 {
                        mine.iter().map(|e| e.latency_ms).sum::<u64>() as f64 / events as f64
                    } else {
                        0.0
                    },
                    acceptance_rate: if events > 0 {
                        accepted as f64 / events as f64
                    } else {
                        0.0
                    },
                    cost_per_accepted: (accepted > 0).then(|| cost_usd / accepted as f64),
                }
            })
            .collect();
        rollups.sort_by(|a, b| {
            b.cost_usd
                .partial_cmp(&a.cost_usd)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.model.cmp(&b.model))
        });
        rollups
    }

    pub fn cost_per_accepted_for(&self, model: &str) -> Option<f64> {
        self.rollups()
            .into_iter()
            .find(|r| r.model == model)
            .and_then(|r| r.cost_per_accepted)
    }

    /// Cheapest model per accepted result (the capability-routing
    /// answer), `None` until some model has an accepted result.
    pub fn cheapest_per_accepted(&self) -> Option<ModelUsageRollup> {
        self.rollups()
            .into_iter()
            .filter(|r| r.cost_per_accepted.is_some())
            .min_by(|a, b| {
                a.cost_per_accepted
                    .partial_cmp(&b.cost_per_accepted)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    }

    /// Burn forecast against `budget_usd` if `planned_events` more
    /// calls run at the observed average cost/acceptance.
    pub fn forecast(&self, budget_usd: f64, planned_events: usize) -> BudgetForecast {
        let budget = if budget_usd.is_finite() && budget_usd > 0.0 {
            budget_usd
        } else {
            0.0
        };
        let spent = self.total_cost_usd();
        let remaining = (budget - spent).max(0.0);
        let burn_per_event = if self.events.is_empty() {
            0.0
        } else {
            spent / self.events.len() as f64
        };
        let accepted = self.accepted_count();
        let burn_per_accepted = (accepted > 0).then(|| spent / accepted as f64);
        let projected_total = spent + burn_per_event * planned_events as f64;
        BudgetForecast {
            budget_usd: budget,
            spent_usd: spent,
            remaining_usd: remaining,
            burn_per_event_usd: burn_per_event,
            burn_per_accepted_usd: burn_per_accepted,
            projected_events_remaining: (burn_per_event > 0.0).then(|| remaining / burn_per_event),
            projected_accepted_remaining: burn_per_accepted
                .filter(|b| *b > 0.0)
                .map(|b| remaining / b),
            projected_total_usd: projected_total,
            over_budget_by_usd: (projected_total - budget).max(0.0),
        }
    }

    /// Feed not-yet-ingested events into `RunEconomics`. Watermarked:
    /// calling twice never double-counts. Returns events ingested.
    pub fn ingest_into(&mut self, economics: &mut RunEconomics) -> usize {
        let mut count = 0;
        while self.ingested < self.events.len() {
            let event = &self.events[self.ingested];
            economics.attempts += 1;
            economics.tokens += event.total_tokens();
            economics.cost_usd += event.sanitized_cost();
            if event.accepted {
                economics.accepted += 1;
            }
            self.ingested += 1;
            count += 1;
        }
        count
    }

    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "usage ledger: {} events · {} tokens · ${:.2} · {} accepted",
            self.events.len(),
            self.total_tokens(),
            self.total_cost_usd(),
            self.accepted_count()
        )];
        if self.events.is_empty() {
            lines.push("  (no usage recorded)".to_string());
            return lines;
        }
        for rollup in self.rollups() {
            lines.push(format!(
                "  {}: {} events · {} tokens ({} in / {} out) · ${:.2} · {:.0}% accepted · cost/accepted {} · avg {:.0}ms",
                rollup.model,
                rollup.events,
                rollup.total_tokens(),
                rollup.input_tokens,
                rollup.output_tokens,
                rollup.cost_usd,
                rollup.acceptance_rate * 100.0,
                rollup
                    .cost_per_accepted
                    .map(|c| format!("${c:.2}"))
                    .unwrap_or_else(|| "n/a".into()),
                rollup.avg_latency_ms
            ));
        }
        lines
    }

    pub fn report(&self) -> String {
        self.lines().join("\n")
    }
}


#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn ue383_usage_ledger_rollups_and_forecast() {
        let mut ledger = UsageLedger::default();
        ledger.record_usage("cheap", 1000, 500, 0.10, 800, true);
        ledger.record_usage("cheap", 1000, 500, 0.10, 1200, false);
        ledger.record_usage("pricey", 2000, 1000, 1.00, 3000, true);
        ledger.record_usage("pricey", 0, 0, -5.0, 0, false); // bad cost sanitized
        assert_eq!(ledger.total_tokens(), 6000);
        assert!((ledger.total_cost_usd() - 1.20).abs() < 1e-9);
        let rollups = ledger.rollups();
        assert_eq!(rollups[0].model, "pricey"); // highest spend first
        assert_eq!(ledger.cost_per_accepted_for("cheap"), Some(0.20));
        assert_eq!(ledger.cheapest_per_accepted().unwrap().model, "cheap");
        let forecast = ledger.forecast(2.40, 4);
        assert!((forecast.remaining_usd - 1.20).abs() < 1e-9);
        assert!((forecast.burn_per_event_usd - 0.30).abs() < 1e-9);
        assert!((forecast.projected_events_remaining.unwrap() - 4.0).abs() < 1e-9);
        assert!((forecast.projected_total_usd - 2.40).abs() < 1e-9);
        assert_eq!(forecast.over_budget_by_usd, 0.0);
        assert!(ledger.lines()[0].contains("4 events"));
    }

    #[test]
    fn ue383_usage_ingestion_never_double_counts() {
        let mut ledger = UsageLedger::default();
        ledger.record_usage("m", 100, 50, 0.30, 100, true);
        let mut economics = RunEconomics::default();
        assert_eq!(ledger.ingest_into(&mut economics), 1);
        assert_eq!(ledger.ingest_into(&mut economics), 0);
        assert_eq!(economics.attempts, 1);
        assert_eq!(economics.tokens, 150);
        assert_eq!(economics.accepted, 1);
        ledger.record_usage("m", 10, 10, 0.10, 50, false);
        assert_eq!(ledger.ingest_into(&mut economics), 1);
        assert_eq!(economics.attempts, 2);
        assert!((economics.cost_usd - 0.40).abs() < 1e-9);
    }

    #[test]
    fn run_economics_records_attempts_and_outcomes() {
        let mut economics = RunEconomics::default();
        economics.record_attempt(1_000, 0.50);
        economics.record_attempt(500, -1.0); // bad cost ignored, attempt counts
        economics.record_accepted(6.0);
        economics.record_rejected(true);
        economics.record_rejected(false);
        assert_eq!(economics.attempts, 2);
        assert_eq!(economics.tokens, 1_500);
        assert_eq!(economics.cost_usd, 0.50);
        assert_eq!(economics.accepted, 1);
        assert_eq!(economics.human_review_minutes, 6.0);
        assert_eq!(economics.false_rejects, 1);
        assert_eq!(economics.cost_per_accepted(), Some(0.50));
    }
}
