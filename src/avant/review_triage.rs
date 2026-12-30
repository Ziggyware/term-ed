//! AV-63 — Review Triage Heatmap.
//!
//! A reviewer opening a large change set should start where the risk is,
//! not at the first file alphabetically. This core scores each changed
//! file from churn, complexity delta, test coverage of the change, and
//! security sensitivity, buckets it Critical/High/Medium/Low, and says
//! why in plain reasons. Generated files are demoted (spot-check, don't
//! read); binary files are flagged as inspect-don't-read. Scores are
//! integer and explainable — a triage heuristic, not a verdict.
//!
//! This is **not** review/test feedback (in flight): nothing here reads
//! the diff body or runs checks; it only orders the queue.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    pub added: u32,
    pub deleted: u32,
    /// Absolute complexity delta attributable to this file (sign kept so
    /// large decreases still draw a glance).
    pub complexity_delta: i32,
    pub touches_tests: bool,
    pub security_sensitive: bool,
    pub generated: bool,
    pub binary: bool,
}

impl ChangedFile {
    pub fn new(path: impl Into<String>, added: u32, deleted: u32) -> Self {
        Self {
            path: path.into(),
            added,
            deleted,
            complexity_delta: 0,
            touches_tests: false,
            security_sensitive: false,
            generated: false,
            binary: false,
        }
    }

    pub fn churn(self) -> u32 {
        self.added.saturating_add(self.deleted)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RiskBand {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriageEntry {
    pub path: String,
    pub churn: u32,
    pub score: u32,
    pub band: RiskBand,
    pub reasons: Vec<String>,
}

fn band_for(score: u32) -> RiskBand {
    if score >= 320 {
        RiskBand::Critical
    } else if score >= 180 {
        RiskBand::High
    } else if score >= 80 {
        RiskBand::Medium
    } else {
        RiskBand::Low
    }
}

fn score_file(file: &ChangedFile) -> TriageEntry {
    let churn = file.added.saturating_add(file.deleted);
    let mut score = churn.min(1000) / 5;
    let complexity = file.complexity_delta.unsigned_abs().min(30);
    score = score.saturating_add(complexity * 8);
    let mut reasons = Vec::new();
    if file.security_sensitive {
        score = score.saturating_add(180);
        reasons.push("security-sensitive surface".to_string());
    }
    if churn >= 300 {
        reasons.push(format!("large churn ({churn} lines)"));
    }
    if complexity >= 20 {
        reasons.push(format!("complexity swing ({:+})", file.complexity_delta));
    }
    if !file.touches_tests && churn > 50 && !file.generated {
        score = score.saturating_add(60);
        reasons.push("no tests touched".to_string());
    }
    if file.binary {
        score = score.saturating_add(40);
        reasons.push("binary asset — inspect, do not read".to_string());
    }
    if file.generated {
        score /= 4;
        reasons.push("generated — spot-check only".to_string());
    }
    TriageEntry {
        path: file.path.clone(),
        churn,
        score,
        band: band_for(score),
        reasons,
    }
}

/// Score and order a change set, riskiest first (ties: larger churn,
/// then path).
pub fn triage(files: &[ChangedFile]) -> Vec<TriageEntry> {
    let mut entries: Vec<TriageEntry> = files.iter().map(score_file).collect();
    entries.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.churn.cmp(&a.churn))
            .then_with(|| a.path.cmp(&b.path))
    });
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn security_sensitive_uncovered_change_tops_the_queue() {
        let auth = ChangedFile {
            security_sensitive: true,
            complexity_delta: 25,
            ..ChangedFile::new("src/auth.rs", 400, 100)
        };
        let readme = ChangedFile::new("README.md", 10, 2);
        let ranked = triage(&[readme, auth]);
        assert_eq!(ranked[0].path, "src/auth.rs");
        assert_eq!(ranked[0].band, RiskBand::Critical);
        assert!(
            ranked[0]
                .reasons
                .iter()
                .any(|r| r.contains("security-sensitive"))
        );
        assert!(
            ranked[0]
                .reasons
                .iter()
                .any(|r| r.contains("no tests touched"))
        );
        assert_eq!(ranked[1].band, RiskBand::Low);
    }

    #[test]
    fn generated_files_are_demoted_with_a_reason() {
        let generated = ChangedFile {
            generated: true,
            ..ChangedFile::new("src/bindings.gen.rs", 900, 900)
        };
        let hand = ChangedFile::new("src/main.rs", 120, 40);
        let ranked = triage(&[hand, generated]);
        assert_eq!(ranked[0].path, "src/main.rs");
        assert!(ranked[1].reasons.iter().any(|r| r.contains("generated")));
    }

    #[test]
    fn bands_follow_the_thresholds() {
        let quiet = ChangedFile {
            touches_tests: true,
            ..ChangedFile::new("a.rs", 20, 0)
        };
        let medium = ChangedFile {
            touches_tests: true,
            ..ChangedFile::new("b.rs", 500, 0)
        };
        let ranked = triage(&[quiet, medium]);
        assert_eq!(ranked[0].path, "b.rs");
        assert_eq!(ranked[0].band, RiskBand::Medium);
        assert_eq!(ranked[1].band, RiskBand::Low);
    }

    #[test]
    fn churn_is_saturating_and_reasons_are_specific() {
        let file = ChangedFile::new("big.rs", u32::MAX, 10);
        let ranked = triage(&[file]);
        assert_eq!(ranked[0].churn, u32::MAX);
        assert!(ranked[0].reasons.iter().any(|r| r.contains("large churn")));
    }
}
