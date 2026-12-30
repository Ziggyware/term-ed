//! AV-14 — Living Documentation Drift Sentinel.
//!
//! Docs make claims ("`fn render(ctx) -> Frame`"); code drifts away
//! from them silently. The sentinel continuously compares structured
//! claims against the live symbol table and reports three states:
//! the symbol vanished, its signature changed under the docs, or the
//! claim simply hasn't been re-verified in a season. It is a radar,
//! not a gate: it flags and ages, it never blocks.
//!
//! This is **not** a verification gate (in flight): gates permit or
//! refuse an agent run. The sentinel tends the long-lived truth of
//! human documentation between runs.

#[derive(Clone, Debug, PartialEq)]
pub struct Claim {
    /// Document path making the claim, e.g. `docs/rendering.md`.
    pub doc: String,
    pub symbol: String,
    /// Signature as the doc currently states it.
    pub signature: String,
    pub verified_day: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DriftKind {
    Missing,
    SignatureChanged,
    Stale,
}

impl DriftKind {
    pub fn label(self) -> &'static str {
        match self {
            DriftKind::Missing => "symbol-missing",
            DriftKind::SignatureChanged => "signature-changed",
            DriftKind::Stale => "stale",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drift {
    pub doc: String,
    pub symbol: String,
    pub kind: DriftKind,
    pub age_days: u64,
}

/// Claims unreverified for longer than this are stale even when the
/// signature still matches — absence of evidence decays too.
pub const STALE_AFTER_DAYS: u64 = 90;

/// Compare `claims` against the live `(symbol, signature)` table as of
/// `today`. Healthy claims are omitted; drifts sort by doc, symbol.
pub fn check(claims: &[Claim], symbols: &[(String, String)], today: u64) -> Vec<Drift> {
    let mut drifts: Vec<Drift> = Vec::new();
    for claim in claims {
        let age = today.saturating_sub(claim.verified_day);
        let kind = match symbols.iter().find(|(name, _)| name == &claim.symbol) {
            None => Some(DriftKind::Missing),
            Some((_, live_signature)) => {
                if live_signature.trim() != claim.signature.trim() {
                    // A changed signature is reported even if also stale:
                    // it is the more actionable truth.
                    Some(DriftKind::SignatureChanged)
                } else if age > STALE_AFTER_DAYS {
                    Some(DriftKind::Stale)
                } else {
                    None
                }
            }
        };
        if let Some(kind) = kind {
            drifts.push(Drift {
                doc: claim.doc.clone(),
                symbol: claim.symbol.clone(),
                kind,
                age_days: age,
            });
        }
    }
    drifts.sort_by(|a, b| {
        a.doc
            .cmp(&b.doc)
            .then_with(|| a.symbol.cmp(&b.symbol))
            .then_with(|| a.kind.cmp(&b.kind))
    });
    drifts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claim(doc: &str, symbol: &str, signature: &str, verified_day: u64) -> Claim {
        Claim {
            doc: doc.into(),
            symbol: symbol.into(),
            signature: signature.into(),
            verified_day,
        }
    }

    #[test]
    fn all_three_drift_kinds_are_detected() {
        let claims = vec![
            claim("docs/a.md", "gone", "fn gone()", 10),
            claim("docs/a.md", "render", "fn render()", 10),
            claim("docs/b.md", "stable", "fn stable()", 0),
            claim("docs/b.md", "healthy", "fn healthy()", 95),
        ];
        let symbols = vec![
            (
                "render".to_string(),
                "fn render(ctx: &Ctx) -> Frame".to_string(),
            ),
            ("stable".to_string(), "fn stable()".to_string()),
            ("healthy".to_string(), "fn healthy()".to_string()),
        ];
        let drifts = check(&claims, &symbols, 100);
        assert_eq!(drifts.len(), 3);
        assert_eq!(drifts[0].kind, DriftKind::Missing);
        assert_eq!(drifts[1].kind, DriftKind::SignatureChanged);
        assert_eq!(drifts[2].kind, DriftKind::Stale);
        assert_eq!(drifts[2].age_days, 100);
    }

    #[test]
    fn whitespace_only_signature_differences_are_healthy() {
        let claims = vec![claim("docs/a.md", "f", "  fn f()  ", 100)];
        let symbols = vec![("f".to_string(), "fn f()".to_string())];
        assert!(check(&claims, &symbols, 100).is_empty());
    }
}
