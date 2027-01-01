//! Extraction, mutation receipts, context seals, blame, exploit sandbox (UE-562/564/567/576/577).
#[allow(unused_imports)]
use super::*;

// UE-562 [flagship RP-02] Index extraction execution ledger. The planner
// (UE-542) orders extraction jobs; this ledger audits
// execution against the plan: the executed revision must equal the
// pinned revision, dependencies must actually have run first, a
// partial extraction may never present as complete, and per-job
// budget overruns are named instead of silently stale context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractionExecution {
    pub job: String,
    pub kind: String,
    pub planned_rev: String,
    pub executed_rev: String,
    pub dependencies_met: bool,
    pub files_planned: u64,
    pub files_extracted: u64,
    pub presented_complete: bool,
    pub budget_ms: u64,
    pub spent_ms: u64,
}
pub fn extraction_execution_lines(records: &[ExtractionExecution]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "extraction execution: no extraction jobs executed yet".into(),
            "  executed jobs are audited against their plan: revision pin, dependency order, completeness claims and budget".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_files_extracted = 0u64;
    let mut total_spent_ms = 0u64;
    for r in records {
        total_files_extracted += r.files_extracted;
        total_spent_ms += r.spent_ms;
        let mut record_violations = 0u64;
        if blank(&r.job) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no job cannot be audited".into());
        }
        if !blank(&r.job) && !seen.insert(r.job.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.job
            ));
        }
        if !blank(&r.planned_rev) && !blank(&r.executed_rev) && r.planned_rev != r.executed_rev {
            violations += 1;
            record_violations += 1;
            *classes.entry("REVISION PIN MISMATCH").or_insert(0) += 1;
            lines.push(format!("  REVISION PIN MISMATCH: {} — planned rev {} but executed rev {}; index describes another tree", r.job, r.planned_rev, r.executed_rev));
        }
        if r.spent_ms > 0 && blank(&r.executed_rev) {
            violations += 1;
            record_violations += 1;
            *classes.entry("EXECUTED WITHOUT PIN").or_insert(0) += 1;
            lines.push(format!(
                "  EXECUTED WITHOUT PIN: {} — {} ms spent with no executed revision recorded",
                r.job, r.spent_ms
            ));
        }
        if !r.dependencies_met && r.files_extracted > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("OUT-OF-ORDER EXECUTION").or_insert(0) += 1;
            lines.push(format!(
                "  OUT-OF-ORDER EXECUTION: {} — {} file(s) extracted before dependencies completed",
                r.job, r.files_extracted
            ));
        }
        if r.presented_complete && r.files_extracted < r.files_planned {
            violations += 1;
            record_violations += 1;
            *classes.entry("PARTIAL AS COMPLETE").or_insert(0) += 1;
            lines.push(format!(
                "  PARTIAL AS COMPLETE: {} — {}/{} file(s) extracted but presented complete",
                r.job, r.files_extracted, r.files_planned
            ));
        }
        if r.budget_ms > 0 && r.spent_ms > r.budget_ms {
            violations += 1;
            record_violations += 1;
            *classes.entry("BUDGET OVERRUN").or_insert(0) += 1;
            lines.push(format!(
                "  BUDGET OVERRUN: {} — spent {} ms over a {} ms budget",
                r.job, r.spent_ms, r.budget_ms
            ));
        }
        if r.budget_ms == 0 && r.spent_ms > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNBUDGETED EXECUTION").or_insert(0) += 1;
            lines.push(format!(
                "  UNBUDGETED EXECUTION: {} — {} ms spent with no budget at all",
                r.job, r.spent_ms
            ));
        }
        if r.files_extracted > r.files_planned {
            violations += 1;
            record_violations += 1;
            *classes.entry("OVER-EXTRACTION").or_insert(0) += 1;
            lines.push(format!("  OVER-EXTRACTION: {} — extracted {} file(s) against {} planned; plan or count is wrong", r.job, r.files_extracted, r.files_planned));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — executed at the pinned revision, in order, within budget",
                r.job
            ));
        }
    }
    let verdict = if violations > 0 {
        "EXECUTION DIVERGED"
    } else {
        "AS PLANNED"
    };
    let mut out = vec![format!(
        "index extraction execution ledger: {} record(s), {} files extracted, {} ms spent, {violations} violation(s) — {verdict}",
        records.len(),
        total_files_extracted,
        total_spent_ms
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  index extraction execution ledger fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


// UE-564 [flagship RP-03] Mutation subprocess sandbox receipt. PatchProof
// mutation evidence (UE-544) is only as honest as the
// subprocess that produced it. This receipt audits the sandbox:
// escape attempts, timeout kills that must not masquerade as
// mutant kills, exit-code versus verdict consistency, and mutated
// files left behind in the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationSubprocess {
    pub run: String,
    pub mutant: String,
    pub sandbox_enabled: bool,
    pub sandbox_escape_attempts: u64,
    pub timeout_ms: u64,
    pub elapsed_ms: u64,
    pub killed_on_timeout: bool,
    pub exit_success: bool,
    pub mutant_killed: bool,
    pub verdict_recorded: bool,
    pub leftover_mutated_files: u64,
}
pub fn mutation_subprocess_lines(records: &[MutationSubprocess]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "mutation subprocess: no mutation runs receipted yet".into(),
            "  each mutant run receipts its sandbox: escapes, timeout kills, exit/verdict consistency and leftover files".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_sandbox_escape_attempts = 0u64;
    let mut total_leftover_mutated_files = 0u64;
    for r in records {
        total_sandbox_escape_attempts += r.sandbox_escape_attempts;
        total_leftover_mutated_files += r.leftover_mutated_files;
        let mut record_violations = 0u64;
        if blank(&r.run) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no run cannot be audited".into());
        }
        if !blank(&r.run) && !seen.insert(r.run.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.run
            ));
        }
        if !r.sandbox_enabled {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNSANDBOXED MUTATION").or_insert(0) += 1;
            lines.push(format!(
                "  UNSANDBOXED MUTATION: {} — mutant {} ran without a sandbox",
                r.run, r.mutant
            ));
        }
        if r.sandbox_escape_attempts > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("SANDBOX ESCAPE ATTEMPT").or_insert(0) += 1;
            lines.push(format!("  SANDBOX ESCAPE ATTEMPT: {} — {} escape attempt(s); receipt void, investigate before trusting any verdict", r.run, r.sandbox_escape_attempts));
        }
        if r.timeout_ms > 0 && r.elapsed_ms > r.timeout_ms && !r.killed_on_timeout {
            violations += 1;
            record_violations += 1;
            *classes.entry("TIMEOUT NOT ENFORCED").or_insert(0) += 1;
            lines.push(format!(
                "  TIMEOUT NOT ENFORCED: {} — ran {} ms past a {} ms timeout without being killed",
                r.run, r.elapsed_ms, r.timeout_ms
            ));
        }
        if r.killed_on_timeout && r.mutant_killed {
            violations += 1;
            record_violations += 1;
            *classes.entry("TIMEOUT COUNTED AS KILL").or_insert(0) += 1;
            lines.push(format!("  TIMEOUT COUNTED AS KILL: {} — a timeout kill is not a mutant kill; verdict inflated", r.run));
        }
        if r.exit_success && r.mutant_killed {
            violations += 1;
            record_violations += 1;
            *classes.entry("EXIT/VERDICT MISMATCH").or_insert(0) += 1;
            lines.push(format!("  EXIT/VERDICT MISMATCH: {} — tests exited successfully yet mutant recorded killed", r.run));
        }
        if !r.exit_success && !r.mutant_killed && !r.killed_on_timeout && r.verdict_recorded {
            violations += 1;
            record_violations += 1;
            *classes.entry("EXIT/VERDICT MISMATCH").or_insert(0) += 1;
            lines.push(format!(
                "  EXIT/VERDICT MISMATCH: {} — tests failed yet mutant recorded survived",
                r.run
            ));
        }
        if r.leftover_mutated_files > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("LEFTOVER MUTATED FILES").or_insert(0) += 1;
            lines.push(format!(
                "  LEFTOVER MUTATED FILES: {} — {} mutated file(s) left in the tree",
                r.run, r.leftover_mutated_files
            ));
        }
        if r.timeout_ms == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO TIMEOUT").or_insert(0) += 1;
            lines.push(format!(
                "  NO TIMEOUT: {} — mutation subprocess has no timeout bound",
                r.run
            ));
        }
        if !r.verdict_recorded {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO VERDICT RECORDED").or_insert(0) += 1;
            lines.push(format!("  NO VERDICT RECORDED: {} — subprocess finished without recording a mutant verdict", r.run));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — sandboxed, verdict consistent with exit code, tree clean",
                r.run
            ));
        }
    }
    let verdict = if violations > 0 {
        "RECEIPT VOID"
    } else {
        "RECEIPT CLEAN"
    };
    let mut out = vec![format!(
        "mutation subprocess sandbox receipt: {} record(s), {} escape attempts, {} leftover files, {violations} violation(s) — {verdict}",
        records.len(),
        total_sandbox_escape_attempts,
        total_leftover_mutated_files
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  mutation subprocess sandbox receipt fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


// UE-567 [RP-02] Context seal consumption verification. A provenance seal
// (UE-547) is worthless if consumption never
// verifies it. This gate refuses broken seals and expired packs,
// checks the consumer against the seal audience, and names
// hypotheses consumed as facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealConsumption {
    pub pack: String,
    pub seal_valid: bool,
    pub expired: bool,
    pub consumer: String,
    pub consumer_in_audience: bool,
    pub facts: u64,
    pub hypotheses: u64,
    pub hypotheses_consumed_as_facts: u64,
    pub consumed: bool,
}
pub fn seal_consumption_lines(records: &[SealConsumption]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "seal consumption: no context packs consumed yet".into(),
            "  consumption verifies the seal: broken seals and expired packs refused, audience checked, hypotheses stay labeled".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_facts = 0u64;
    let mut total_hypotheses = 0u64;
    for r in records {
        total_facts += r.facts;
        total_hypotheses += r.hypotheses;
        let mut record_violations = 0u64;
        if blank(&r.pack) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no pack cannot be audited".into());
        }
        if !blank(&r.pack) && !seen.insert(r.pack.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.pack
            ));
        }
        if r.consumed && !r.seal_valid {
            violations += 1;
            record_violations += 1;
            *classes.entry("BROKEN SEAL CONSUMED").or_insert(0) += 1;
            lines.push(format!(
                "  BROKEN SEAL CONSUMED: {} — pack consumed despite a broken provenance seal",
                r.pack
            ));
        }
        if !r.consumed && !r.seal_valid {
            violations += 1;
            record_violations += 1;
            *classes.entry("SEAL BROKEN, HELD").or_insert(0) += 1;
            lines.push(format!(
                "  SEAL BROKEN, HELD: {} — seal broken; pack held from consumption until resealed",
                r.pack
            ));
        }
        if r.consumed && r.expired {
            violations += 1;
            record_violations += 1;
            *classes.entry("EXPIRED PACK CONSUMED").or_insert(0) += 1;
            lines.push(format!(
                "  EXPIRED PACK CONSUMED: {} — stale context consumed as current",
                r.pack
            ));
        }
        if r.consumed && !r.consumer_in_audience {
            violations += 1;
            record_violations += 1;
            *classes.entry("AUDIENCE VIOLATION").or_insert(0) += 1;
            lines.push(format!(
                "  AUDIENCE VIOLATION: {} — {} is not in the seal audience",
                r.pack, r.consumer
            ));
        }
        if r.consumed && blank(&r.consumer) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS CONSUMER").or_insert(0) += 1;
            lines.push(format!(
                "  ANONYMOUS CONSUMER: {} — pack consumed by an unnamed consumer",
                r.pack
            ));
        }
        if r.hypotheses_consumed_as_facts > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("HYPOTHESIS AS FACT").or_insert(0) += 1;
            lines.push(format!(
                "  HYPOTHESIS AS FACT: {} — {} hypothesis(es) consumed as established fact",
                r.pack, r.hypotheses_consumed_as_facts
            ));
        }
        if r.hypotheses_consumed_as_facts > r.hypotheses {
            violations += 1;
            record_violations += 1;
            *classes.entry("IMPOSSIBLE CONSUMPTION").or_insert(0) += 1;
            lines.push(format!(
                "  IMPOSSIBLE CONSUMPTION: {} — {} consumed as fact over {} hypotheses",
                r.pack, r.hypotheses_consumed_as_facts, r.hypotheses
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — seal valid, in audience, hypotheses labeled",
                r.pack
            ));
        }
    }
    let verdict = if violations > 0 {
        "SEAL NOT HONORED"
    } else {
        "SEAL VERIFIED"
    };
    let mut out = vec![format!(
        "context seal consumption verification: {} record(s), {} facts, {} hypotheses, {violations} violation(s) — {verdict}",
        records.len(),
        total_facts,
        total_hypotheses
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  context seal consumption verification fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


// UE-576 [flagship AI] Blame archaeology extraction. Intent archaeology
// (UE-556) packs evidence; extraction pulls
// it from git blame and history. Lines with no commit evidence
// are owed an explanation, shallow-clone gaps are named rather
// than hidden, author versus committer confusion is flagged, and
// evidence age is bounded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameArchaeology {
    pub file: String,
    pub lines_total: u64,
    pub lines_with_commit_evidence: u64,
    pub shallow_clone: bool,
    pub shallow_gap_lines: u64,
    pub author_committer_confusions: u64,
    pub oldest_evidence_age_days: u64,
    pub max_evidence_age_days: u64,
    pub extraction_complete: bool,
}
pub fn blame_archaeology_lines(records: &[BlameArchaeology]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "blame archaeology: no files extracted yet".into(),
            "  intent evidence extracts from blame/history; evidence-free lines, shallow gaps and author/committer confusion named".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_lines_total = 0u64;
    let mut total_lines_with_commit_evidence = 0u64;
    for r in records {
        total_lines_total += r.lines_total;
        total_lines_with_commit_evidence += r.lines_with_commit_evidence;
        let mut record_violations = 0u64;
        if blank(&r.file) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no file cannot be audited".into());
        }
        if !blank(&r.file) && !seen.insert(r.file.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.file
            ));
        }
        if !r.extraction_complete {
            violations += 1;
            record_violations += 1;
            *classes.entry("EXTRACTION INCOMPLETE").or_insert(0) += 1;
            lines.push(format!("  EXTRACTION INCOMPLETE: {} — blame/history extraction has not run to completion for this file", r.file));
        }
        if r.lines_with_commit_evidence < r.lines_total {
            violations += 1;
            record_violations += 1;
            *classes.entry("EVIDENCE GAPS").or_insert(0) += 1;
            lines.push(format!("  EVIDENCE GAPS: {} — {}/{} line(s) carry commit evidence; the rest are owed intent", r.file, r.lines_with_commit_evidence, r.lines_total));
        }
        if r.lines_with_commit_evidence > r.lines_total {
            violations += 1;
            record_violations += 1;
            *classes.entry("IMPOSSIBLE EVIDENCE").or_insert(0) += 1;
            lines.push(format!(
                "  IMPOSSIBLE EVIDENCE: {} — evidence lines exceed total lines",
                r.file
            ));
        }
        if r.shallow_clone && r.shallow_gap_lines > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("SHALLOW-CLONE GAP").or_insert(0) += 1;
            lines.push(format!("  SHALLOW-CLONE GAP: {} — {} line(s) have no history inside the shallow clone boundary", r.file, r.shallow_gap_lines));
        }
        if r.author_committer_confusions > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("AUTHOR/COMMITTER CONFUSION").or_insert(0) += 1;
            lines.push(format!("  AUTHOR/COMMITTER CONFUSION: {} — {} line(s) where author and committer diverge and intent is ambiguous", r.file, r.author_committer_confusions));
        }
        if r.max_evidence_age_days > 0 && r.oldest_evidence_age_days > r.max_evidence_age_days {
            violations += 1;
            record_violations += 1;
            *classes.entry("STALE EVIDENCE").or_insert(0) += 1;
            lines.push(format!(
                "  STALE EVIDENCE: {} — oldest evidence {} days old, over the {} day bound",
                r.file, r.oldest_evidence_age_days, r.max_evidence_age_days
            ));
        }
        if r.extraction_complete && r.max_evidence_age_days == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO AGE BUDGET").or_insert(0) += 1;
            lines.push(format!(
                "  NO AGE BUDGET: {} — evidence age has no bound to audit against",
                r.file
            ));
        }
        if r.extraction_complete && r.lines_total == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("EMPTY EXTRACTION").or_insert(0) += 1;
            lines.push(format!("  EMPTY EXTRACTION: {} — extraction completed over zero lines; nothing was actually read", r.file));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — every line carries commit evidence within age bound",
                r.file
            ));
        }
    }
    let verdict = if violations > 0 {
        "ARCHAEOLOGY OWED"
    } else {
        "EVIDENCE EXTRACTED"
    };
    let mut out = vec![format!(
        "blame archaeology extraction: {} record(s), {} lines, {} lines with evidence, {violations} violation(s) — {verdict}",
        records.len(),
        total_lines_total,
        total_lines_with_commit_evidence
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  blame archaeology extraction fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


// UE-577 [AI] Exploit test sandbox execution. The security adversary gate
// (UE-557) demands exploit proof;
// this audit governs where proof runs: sandbox only, no network
// egress, never against the real workspace, and reproducible
// across runs before it counts as proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExploitSandbox {
    pub exploit: String,
    pub ran_in_sandbox: bool,
    pub network_egress_attempts: u64,
    pub ran_against_real_workspace: bool,
    pub runs: u64,
    pub reproduced_runs: u64,
    pub proof_recorded: bool,
}
pub fn exploit_sandbox_lines(records: &[ExploitSandbox]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "exploit sandbox: no exploit tests executed yet".into(),
            "  exploits execute only in a sandbox with no egress, never on the real workspace, reproducibly".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_runs = 0u64;
    let mut total_network_egress_attempts = 0u64;
    for r in records {
        total_runs += r.runs;
        total_network_egress_attempts += r.network_egress_attempts;
        let mut record_violations = 0u64;
        if blank(&r.exploit) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no exploit cannot be audited".into());
        }
        if !blank(&r.exploit) && !seen.insert(r.exploit.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.exploit
            ));
        }
        if !r.ran_in_sandbox {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNSANDBOXED EXPLOIT").or_insert(0) += 1;
            lines.push(format!(
                "  UNSANDBOXED EXPLOIT: {} — exploit executed outside a sandbox",
                r.exploit
            ));
        }
        if r.network_egress_attempts > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NETWORK EGRESS ATTEMPTED").or_insert(0) += 1;
            lines.push(format!(
                "  NETWORK EGRESS ATTEMPTED: {} — {} egress attempt(s) from the exploit sandbox",
                r.exploit, r.network_egress_attempts
            ));
        }
        if r.ran_against_real_workspace {
            violations += 1;
            record_violations += 1;
            *classes.entry("REAL WORKSPACE TARGET").or_insert(0) += 1;
            lines.push(format!("  REAL WORKSPACE TARGET: {} — exploit ran against the real workspace; refused class", r.exploit));
        }
        if r.runs > 0 && r.reproduced_runs < r.runs {
            violations += 1;
            record_violations += 1;
            *classes.entry("NON-REPRODUCIBLE PROOF").or_insert(0) += 1;
            lines.push(format!(
                "  NON-REPRODUCIBLE PROOF: {} — reproduced {}/{} runs; flaky proof is not proof",
                r.exploit, r.reproduced_runs, r.runs
            ));
        }
        if r.reproduced_runs > r.runs {
            violations += 1;
            record_violations += 1;
            *classes.entry("IMPOSSIBLE REPRODUCTION").or_insert(0) += 1;
            lines.push(format!(
                "  IMPOSSIBLE REPRODUCTION: {} — {} reproductions over {} runs",
                r.exploit, r.reproduced_runs, r.runs
            ));
        }
        if r.runs == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NEVER RUN").or_insert(0) += 1;
            lines.push(format!(
                "  NEVER RUN: {} — exploit test exists but has never executed",
                r.exploit
            ));
        }
        if !r.proof_recorded {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO PROOF RECORDED").or_insert(0) += 1;
            lines.push(format!(
                "  NO PROOF RECORDED: {} — execution left no recorded proof artifact",
                r.exploit
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — sandboxed, no egress, reproducible",
                r.exploit
            ));
        }
    }
    let verdict = if violations > 0 {
        "SANDBOX BREACHED"
    } else {
        "PROOF CONTAINED"
    };
    let mut out = vec![format!(
        "exploit test sandbox execution: {} record(s), {} runs, {} egress attempts, {violations} violation(s) — {verdict}",
        records.len(),
        total_runs,
        total_network_egress_attempts
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  exploit test sandbox execution fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


#[cfg(test)]
mod tests {
    use super::super::*;

    fn extraction_execution_healthy() -> ExtractionExecution {
        ExtractionExecution {
            job: "symbols".into(),
            kind: "symbols".into(),
            planned_rev: "abc123".into(),
            executed_rev: "abc123".into(),
            dependencies_met: true,
            files_planned: 40,
            files_extracted: 40,
            presented_complete: true,
            budget_ms: 1000,
            spent_ms: 500,
        }
    }
    #[test]
    fn extraction_execution_flags_violation() {
        let mut r = extraction_execution_healthy();
        r.executed_rev = "def456".into();
        let t = extraction_execution_lines(&[r]).join("\n");
        assert!(t.contains("REVISION PIN MISMATCH"), "{t}");
        assert!(t.contains("EXECUTION DIVERGED"), "{t}");
    }
    #[test]
    fn extraction_execution_healthy_and_empty() {
        let t = extraction_execution_lines(&[extraction_execution_healthy()]).join("\n");
        assert!(t.contains("AS PLANNED"), "{t}");
        assert!(extraction_execution_lines(&[])[0].contains("no extraction jobs executed"));
    }

    fn mutation_subprocess_healthy() -> MutationSubprocess {
        MutationSubprocess {
            run: "mut-run-1".into(),
            mutant: "negate-condition".into(),
            sandbox_enabled: true,
            sandbox_escape_attempts: 0,
            timeout_ms: 1000,
            elapsed_ms: 100,
            killed_on_timeout: false,
            exit_success: false,
            mutant_killed: true,
            verdict_recorded: true,
            leftover_mutated_files: 0,
        }
    }
    #[test]
    fn mutation_subprocess_flags_violation() {
        let mut r = mutation_subprocess_healthy();
        r.sandbox_escape_attempts = 2;
        let t = mutation_subprocess_lines(&[r]).join("\n");
        assert!(t.contains("SANDBOX ESCAPE ATTEMPT"), "{t}");
        assert!(t.contains("RECEIPT VOID"), "{t}");
    }
    #[test]
    fn mutation_subprocess_healthy_and_empty() {
        let t = mutation_subprocess_lines(&[mutation_subprocess_healthy()]).join("\n");
        assert!(t.contains("RECEIPT CLEAN"), "{t}");
        assert!(mutation_subprocess_lines(&[])[0].contains("no mutation runs receipted"));
    }

    fn seal_consumption_healthy() -> SealConsumption {
        SealConsumption {
            pack: "pack-1".into(),
            seal_valid: true,
            expired: false,
            consumer: "planner".into(),
            consumer_in_audience: true,
            facts: 5,
            hypotheses: 2,
            hypotheses_consumed_as_facts: 0,
            consumed: true,
        }
    }
    #[test]
    fn seal_consumption_flags_violation() {
        let mut r = seal_consumption_healthy();
        r.seal_valid = false;
        let t = seal_consumption_lines(&[r]).join("\n");
        assert!(t.contains("BROKEN SEAL CONSUMED"), "{t}");
        assert!(t.contains("SEAL NOT HONORED"), "{t}");
    }
    #[test]
    fn seal_consumption_healthy_and_empty() {
        let t = seal_consumption_lines(&[seal_consumption_healthy()]).join("\n");
        assert!(t.contains("SEAL VERIFIED"), "{t}");
        assert!(seal_consumption_lines(&[])[0].contains("no context packs consumed"));
    }

    fn blame_archaeology_healthy() -> BlameArchaeology {
        BlameArchaeology {
            file: "src/app.rs".into(),
            lines_total: 100,
            lines_with_commit_evidence: 100,
            shallow_clone: false,
            shallow_gap_lines: 0,
            author_committer_confusions: 0,
            oldest_evidence_age_days: 30,
            max_evidence_age_days: 365,
            extraction_complete: true,
        }
    }
    #[test]
    fn blame_archaeology_flags_violation() {
        let mut r = blame_archaeology_healthy();
        r.lines_with_commit_evidence = 40;
        let t = blame_archaeology_lines(&[r]).join("\n");
        assert!(t.contains("EVIDENCE GAPS"), "{t}");
        assert!(t.contains("ARCHAEOLOGY OWED"), "{t}");
    }
    #[test]
    fn blame_archaeology_healthy_and_empty() {
        let t = blame_archaeology_lines(&[blame_archaeology_healthy()]).join("\n");
        assert!(t.contains("EVIDENCE EXTRACTED"), "{t}");
        assert!(blame_archaeology_lines(&[])[0].contains("no files extracted"));
    }

    fn exploit_sandbox_healthy() -> ExploitSandbox {
        ExploitSandbox {
            exploit: "sqli-login".into(),
            ran_in_sandbox: true,
            network_egress_attempts: 0,
            ran_against_real_workspace: false,
            runs: 3,
            reproduced_runs: 3,
            proof_recorded: true,
        }
    }
    #[test]
    fn exploit_sandbox_flags_violation() {
        let mut r = exploit_sandbox_healthy();
        r.network_egress_attempts = 1;
        let t = exploit_sandbox_lines(&[r]).join("\n");
        assert!(t.contains("NETWORK EGRESS ATTEMPTED"), "{t}");
        assert!(t.contains("SANDBOX BREACHED"), "{t}");
    }
    #[test]
    fn exploit_sandbox_healthy_and_empty() {
        let t = exploit_sandbox_lines(&[exploit_sandbox_healthy()]).join("\n");
        assert!(t.contains("PROOF CONTAINED"), "{t}");
        assert!(exploit_sandbox_lines(&[])[0].contains("no exploit tests executed"));
    }
}
