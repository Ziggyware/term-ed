//! UE-531..UE-535: capability drift, A2A heartbeat/escrow, memory conflicts, checkpoint replay.
#[allow(unused_imports)]
use super::*;

// UE round 27 part 3 (UE-531..UE-535): AI custody spines.
// Deterministic only: no IO, no auto-apply, no authority widening.
// Helpers pct/blank/money/fnv1a and BTreeMap/BTreeSet come from the
// ai_custody.rs header this fragment is concatenated after.

// UE-531 [flagship MCP RP-06] Capability drift quarantine. A server's
// approved baseline is compared with its latest snapshot; tools that
// appeared, vanished, changed schema, or escalated authority are named,
// and any new/escalated write-or-stronger tool is quarantined pending
// re-approval instead of silently joining the agent's tool surface.
// Each tool entry is "name|authority|schema_hash" with authority one of
// read/write/execute/delegate/payment (anything else ranks as unknown).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilitySnapshot {
    pub server: String,
    pub is_baseline: bool,
    pub captured_day: u64,
    pub approved_by: String,
    pub tools: Vec<String>,
}
pub(super) fn ue531_rank(authority: &str) -> u64 {
    match authority {
        "read" => 1,
        "write" => 2,
        "execute" => 3,
        "delegate" => 4,
        "payment" => 5,
        _ => 0,
    }
}
pub(super) fn ue531_tool_map(
    snap: &CapabilitySnapshot,
) -> (BTreeMap<String, (String, String)>, Vec<String>, Vec<String>) {
    let (mut map, mut malformed, mut conflicts) = (BTreeMap::new(), Vec::new(), Vec::new());
    for entry in &snap.tools {
        let parts: Vec<&str> = entry.split('|').collect();
        if parts.len() != 3 || blank(parts[0]) || blank(parts[2]) {
            malformed.push(entry.clone());
            continue;
        }
        let name = parts[0].trim().to_ascii_lowercase();
        let value = (
            parts[1].trim().to_ascii_lowercase(),
            parts[2].trim().to_string(),
        );
        match map.get(&name) {
            Some(old) if *old != value => conflicts.push(name),
            Some(_) => {}
            None => {
                map.insert(name, value);
            }
        }
    }
    (map, malformed, conflicts)
}
pub fn capability_drift_lines(snapshots: &[CapabilitySnapshot]) -> Vec<String> {
    if snapshots.is_empty() {
        return vec![
            "MCP capability drift: no capability snapshots recorded yet".into(),
            "  snapshot each server at approval time as the baseline; later \
             snapshots will be diffed here and new write/execute tools \
             quarantined pending re-approval"
                .into(),
        ];
    }
    let mut by_server: BTreeMap<String, Vec<&CapabilitySnapshot>> = BTreeMap::new();
    let mut invalid = 0usize;
    for snap in snapshots {
        if blank(&snap.server) {
            invalid += 1;
        } else {
            by_server
                .entry(snap.server.trim().to_ascii_lowercase())
                .or_default()
                .push(snap);
        }
    }
    let mut lines = vec![format!(
        "MCP capability drift: {} snapshot(s) over {} server(s){}",
        snapshots.len(),
        by_server.len(),
        if invalid > 0 {
            format!("; {invalid} snapshot(s) discarded (blank server)")
        } else {
            String::new()
        }
    )];
    let (mut clean, mut quarantined_servers, mut total_quarantined) = (0usize, 0usize, 0usize);
    for (server, group) in &by_server {
        let baselines: Vec<&&CapabilitySnapshot> =
            group.iter().filter(|s| s.is_baseline).collect();
        let latest = group.iter().filter(|s| !s.is_baseline).max_by_key(|s| s.captured_day);
        let Some(baseline) = baselines.iter().min_by_key(|s| s.captured_day) else {
            // No approved baseline: nothing from this server is trusted yet.
            let strong: Vec<String> = latest
                .map(|s| {
                    ue531_tool_map(s)
                        .0
                        .into_iter()
                        .filter(|(_, (auth, _))| ue531_rank(auth) >= 2)
                        .map(|(name, (auth, _))| format!("{name} ({auth})"))
                        .collect()
                })
                .unwrap_or_default();
            total_quarantined += strong.len();
            quarantined_servers += 1;
            lines.push(format!(
                "  QUARANTINE {server}: no approved baseline; {} write-or-stronger \
                 tool(s) held pending first approval{}",
                strong.len(),
                if strong.is_empty() {
                    String::new()
                } else {
                    format!(": {}", strong.join(", "))
                }
            ));
            continue;
        };
        let Some(latest) = latest else {
            lines.push(format!(
                "  AWAITING {server}: baseline day {} only; no later snapshot to diff",
                baseline.captured_day
            ));
            continue;
        };
        let (base, base_bad, base_conf) = ue531_tool_map(baseline);
        let (now, now_bad, now_conf) = ue531_tool_map(latest);
        let (mut added, mut removed, mut schema_changed, mut quarantine) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut escalated = 0usize;
        for (name, (auth, schema)) in &now {
            match base.get(name) {
                None => {
                    added.push(format!("{name} ({auth})"));
                    if ue531_rank(auth) >= 2 || ue531_rank(auth) == 0 {
                        quarantine.push(format!("{name} (new {auth})"));
                    }
                }
                Some((old_auth, old_schema)) => {
                    if ue531_rank(auth) > ue531_rank(old_auth) {
                        escalated += 1;
                        quarantine.push(format!("{name} (authority {old_auth} -> {auth})"));
                    } else if schema != old_schema {
                        schema_changed.push(name.clone());
                        if ue531_rank(auth) >= 2 {
                            quarantine.push(format!("{name} (schema changed, {auth})"));
                        }
                    }
                }
            }
        }
        for name in base.keys() {
            if !now.contains_key(name) {
                removed.push(name.clone());
            }
        }
        let union = base.keys().chain(now.keys()).collect::<BTreeSet<_>>().len() as u64;
        let changed = (added.len() + removed.len() + schema_changed.len() + escalated) as u64;
        let mut notes: Vec<String> = Vec::new();
        if baselines.len() > 1 {
            notes.push(format!("{} baselines recorded, earliest used", baselines.len()));
        }
        if blank(&baseline.approved_by) {
            notes.push("baseline has no approver (untrusted)".into());
            quarantine.push("entire baseline (no approver)".into());
        }
        if !base_bad.is_empty() || !now_bad.is_empty() {
            notes.push(format!(
                "{} malformed tool entr(ies) ignored",
                base_bad.len() + now_bad.len()
            ));
        }
        if !base_conf.is_empty() || !now_conf.is_empty() {
            notes.push(format!(
                "conflicting duplicate tool definitions: {}",
                base_conf.iter().chain(now_conf.iter()).cloned().collect::<Vec<_>>().join(", ")
            ));
            quarantine.extend(base_conf.iter().chain(now_conf.iter()).cloned());
        }
        quarantine.sort();
        quarantine.dedup();
        let severity = (quarantine.len() as u64 * 25
            + removed.len() as u64 * 10
            + schema_changed.len() as u64 * 10
            + added.len() as u64 * 2)
            .min(100);
        let fingerprint = fnv1a(&format!("{server}|{:?}", now.keys().collect::<Vec<_>>()));
        if quarantine.is_empty() && changed == 0 && notes.is_empty() {
            clean += 1;
            lines.push(format!(
                "  CLEAN {server}: {} tool(s) match baseline day {} (fingerprint {fingerprint:016x})",
                now.len(),
                baseline.captured_day
            ));
        } else {
            if !quarantine.is_empty() {
                quarantined_servers += 1;
                total_quarantined += quarantine.len();
            }
            lines.push(format!(
                "  {} {server}: drift {:.0}% of {} tool(s), severity {severity}/100; \
                 added [{}]; removed [{}]; schema-changed [{}]; quarantined [{}]{}",
                if quarantine.is_empty() { "DRIFT" } else { "QUARANTINE" },
                pct(changed, union),
                union,
                added.join(", "),
                removed.join(", "),
                schema_changed.join(", "),
                quarantine.join(", "),
                if notes.is_empty() {
                    String::new()
                } else {
                    format!("; {}", notes.join("; "))
                }
            ));
        }
    }
    lines.push(format!(
        "verdict: {clean} server(s) clean, {quarantined_servers} with quarantined \
         tools ({total_quarantined} tool(s) held) — quarantined tools stay off the \
         agent surface until a human re-approves a new baseline"
    ));
    lines
}

// UE-532 [A2A] Task streaming heartbeat monitor. A heartbeat proves the
// peer is alive, not that the task is progressing: this spine separates
// healthy, degraded, heartbeat-only stalled (zombie), and silent tasks,
// prices reconnect backoff deterministically, and names tasks to escalate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskHeartbeat {
    pub task: String,
    pub peer: String,
    pub expected_interval_secs: u64,
    pub last_beat_secs_ago: u64,
    pub last_progress_secs_ago: u64,
    pub progress_pct: u64,
    pub beats_received: u64,
    pub beats_missed: u64,
    pub reconnect_attempts: u64,
    pub state: String,
}
pub fn task_heartbeat_lines(beats: &[TaskHeartbeat]) -> Vec<String> {
    if beats.is_empty() {
        return vec![
            "A2A task heartbeat: no streaming tasks being monitored yet".into(),
            "  delegated tasks will report expected interval, last beat and \
             last progress here; silent and heartbeat-only stalled tasks \
             will be named for escalation"
                .into(),
        ];
    }
    let mut seen: BTreeSet<String> = BTreeSet::new();
    // (severity rank, silence intervals, line, escalation name)
    let mut rows: Vec<(u64, u64, String, Option<String>)> = Vec::new();
    let (mut healthy, mut degraded, mut stalled, mut silent, mut terminal, mut invalid) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    for b in beats {
        let state = b.state.trim().to_ascii_lowercase();
        let name = if blank(&b.task) { "<unnamed>" } else { b.task.trim() };
        let mut issues: Vec<String> = Vec::new();
        if blank(&b.task) || blank(&b.peer) {
            issues.push("task/peer identity missing".into());
        }
        if !seen.insert(name.to_ascii_lowercase()) {
            issues.push("duplicate heartbeat record for this task".into());
        }
        if b.expected_interval_secs == 0 {
            issues.push("expected interval is zero".into());
        }
        if b.progress_pct > 100 {
            issues.push(format!("progress {}% exceeds 100%", b.progress_pct));
        }
        if !matches!(state.as_str(), "streaming" | "reconnecting" | "completed" | "failed" | "cancelled") {
            issues.push(format!("unknown state '{}'", b.state));
        }
        if state == "completed" && b.progress_pct != 100 {
            issues.push(format!("completed at {}% progress", b.progress_pct));
        }
        if !issues.is_empty() {
            invalid += 1;
            rows.push((5, 0, format!("  INVALID {name}: {}", issues.join("; ")), None));
            continue;
        }
        if matches!(state.as_str(), "completed" | "failed" | "cancelled") {
            terminal += 1;
            rows.push((
                0,
                0,
                format!("  TERMINAL {name} ({state}, {}% progress, peer {})", b.progress_pct, b.peer),
                None,
            ));
            continue;
        }
        let interval = b.expected_interval_secs;
        let silence = b.last_beat_secs_ago / interval;
        let progress_window = interval.saturating_mul(12).max(120);
        let reliability = pct(b.beats_received, b.beats_received + b.beats_missed);
        let backoff = (1u64 << b.reconnect_attempts.min(6) as u32).min(60);
        let detail = format!(
            "peer {}, {}% progress, last beat {}s ago ({silence} interval(s)), \
             last progress {}s ago, beat reliability {reliability:.0}%, \
             reconnect attempts {} (next backoff {backoff}s)",
            b.peer, b.progress_pct, b.last_beat_secs_ago, b.last_progress_secs_ago,
            b.reconnect_attempts
        );
        if silence > 3 {
            silent += 1;
            let escalate = silence > 8 || b.reconnect_attempts >= 5;
            rows.push((
                4,
                silence,
                format!(
                    "  SILENT {name}: {detail}{}",
                    if escalate {
                        " — ESCALATE: peer presumed dead, re-delegate or cancel"
                    } else if state == "reconnecting" {
                        " — reconnecting within backoff budget"
                    } else {
                        " — awaiting reconnect"
                    }
                ),
                escalate.then(|| name.to_string()),
            ));
        } else if b.last_progress_secs_ago > progress_window && b.progress_pct < 100 {
            stalled += 1;
            let escalate = b.last_progress_secs_ago > progress_window.saturating_mul(4);
            rows.push((
                3,
                silence,
                format!(
                    "  STALLED {name}: heartbeat alive but no progress beyond \
                     {progress_window}s window; {detail}{}",
                    if escalate { " — ESCALATE: zombie task, cancel and re-delegate" } else { "" }
                ),
                escalate.then(|| name.to_string()),
            ));
        } else if silence > 2 || reliability < 80.0 || state == "reconnecting" {
            degraded += 1;
            rows.push((2, silence, format!("  DEGRADED {name}: {detail}"), None));
        } else {
            healthy += 1;
            rows.push((1, silence, format!("  HEALTHY {name}: {detail}"), None));
        }
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let escalate: Vec<String> = rows.iter().filter_map(|r| r.3.clone()).collect();
    let mut lines = vec![format!(
        "A2A task heartbeat: {} task(s) — {healthy} healthy, {degraded} degraded, \
         {stalled} stalled, {silent} silent, {terminal} terminal, {invalid} invalid",
        beats.len()
    )];
    lines.extend(rows.into_iter().map(|r| r.2));
    lines.push(format!(
        "verdict: {}",
        if escalate.is_empty() {
            "no escalation required; keep monitoring".to_string()
        } else {
            format!(
                "escalate {} task(s) now: {} — a heartbeat is not progress",
                escalate.len(),
                escalate.join(", ")
            )
        }
    ));
    lines
}

// UE-533 [flagship A2A RP-07] Delegation evidence escrow release gate.
// Evidence is held in escrow until every required item is presented and
// every verification gate passes; partial release is refused outright
// with the missing items named, and a duplicate release for the same
// delegation is refused so escrow can never be paid out twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscrowRelease {
    pub delegation: String,
    pub delegate: String,
    pub required_evidence: Vec<String>,
    pub presented_evidence: Vec<String>,
    pub gates_passed: Vec<String>,
    pub gates_failed: Vec<String>,
    pub amount_cents: u64,
    pub approver: String,
    pub requested_day: u64,
    pub expires_day: u64,
    pub now_day: u64,
}
pub(super) fn ue533_keys(items: &[String]) -> BTreeMap<String, String> {
    items
        .iter()
        .filter(|i| !blank(i))
        .map(|i| (i.trim().to_ascii_lowercase(), i.trim().to_string()))
        .collect()
}
pub fn escrow_release_lines(releases: &[EscrowRelease]) -> Vec<String> {
    if releases.is_empty() {
        return vec![
            "evidence escrow: no escrow releases requested yet".into(),
            "  delegation evidence will be held here until every required \
             item is presented and every gate passes; partial release is \
             refused with missing items named"
                .into(),
        ];
    }
    let mut lines = vec![format!("evidence escrow: {} release request(s)", releases.len())];
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let (mut released, mut refused) = (0usize, 0usize);
    let (mut releasable_cents, mut held_cents) = (0u64, 0u64);
    for r in releases {
        let name = if blank(&r.delegation) { "<unnamed>" } else { r.delegation.trim() };
        let required = ue533_keys(&r.required_evidence);
        let presented = ue533_keys(&r.presented_evidence);
        let passed = ue533_keys(&r.gates_passed);
        let failed = ue533_keys(&r.gates_failed);
        let missing: Vec<String> = required
            .iter()
            .filter(|(k, _)| !presented.contains_key(*k))
            .map(|(_, v)| v.clone())
            .collect();
        let extra: Vec<String> = presented
            .iter()
            .filter(|(k, _)| !required.contains_key(*k))
            .map(|(_, v)| v.clone())
            .collect();
        let contradicted: Vec<String> = passed
            .keys()
            .filter(|k| failed.contains_key(*k))
            .cloned()
            .collect();
        let mut blockers: Vec<String> = Vec::new();
        let duplicate = !seen.insert(name.to_ascii_lowercase());
        if duplicate {
            blockers.push("duplicate release for this delegation (double-release refused)".into());
        }
        if blank(&r.delegation) || blank(&r.delegate) {
            blockers.push("delegation/delegate identity missing".into());
        }
        if blank(&r.approver) {
            blockers.push("no approver named".into());
        }
        if required.is_empty() {
            blockers.push("no required evidence defined (empty escrow releases nothing)".into());
        }
        if !missing.is_empty() {
            blockers.push(format!("missing evidence: {}", missing.join(", ")));
        }
        if passed.is_empty() {
            blockers.push("no verification gate has passed".into());
        }
        if !failed.is_empty() {
            blockers.push(format!(
                "failed gate(s): {}",
                failed.values().cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        if !contradicted.is_empty() {
            blockers.push(format!("gate(s) both passed and failed: {}", contradicted.join(", ")));
        }
        if r.requested_day > r.now_day {
            blockers.push("request dated in the future".into());
        }
        if r.expires_day <= r.requested_day {
            blockers.push("expiry not after request day".into());
        } else if r.now_day > r.expires_day {
            blockers.push(format!("escrow expired day {}", r.expires_day));
        }
        let presented_required = required.len() - missing.len();
        let completeness = pct(presented_required as u64, required.len() as u64);
        if blockers.is_empty() {
            released += 1;
            releasable_cents += r.amount_cents;
            lines.push(format!(
                "  RELEASE {name} to {}: {}/{} evidence item(s) ({completeness:.0}%), \
                 {} gate(s) passed, {} released, approved by {}{}",
                r.delegate,
                presented_required,
                required.len(),
                passed.len(),
                money(r.amount_cents),
                r.approver,
                if extra.is_empty() {
                    String::new()
                } else {
                    format!("; note unrequired evidence ignored: {}", extra.join(", "))
                }
            ));
        } else {
            refused += 1;
            if !duplicate {
                held_cents += r.amount_cents;
            }
            lines.push(format!(
                "  {} {name}: {} of {} held ({completeness:.0}% evidence complete); {}",
                if missing.is_empty() { "REFUSED" } else { "PARTIAL REFUSED" },
                money(0),
                money(r.amount_cents),
                blockers.join("; ")
            ));
        }
    }
    lines.push(format!(
        "verdict: {released} release(s) approved totalling {}, {refused} refused \
         with {} still held — escrow releases whole or not at all",
        money(releasable_cents),
        money(held_cents)
    ));
    lines
}

// UE-534 [agentic RP-02] Agent-memory conflict resolution. Contradictory
// remembered decisions are scored deterministically by source authority,
// evidence count, and recency; a clear winner supersedes the loser by
// name, while a close or evidence-free conflict stays unresolved and
// blocks reliance on that topic until a human settles it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryConflict {
    pub topic: String,
    pub claim_a: String,
    pub claim_b: String,
    pub source_a: String,
    pub source_b: String,
    pub authority_a: u64,
    pub authority_b: u64,
    pub day_a: u64,
    pub day_b: u64,
    pub evidence_a: u64,
    pub evidence_b: u64,
}
pub(super) fn ue534_score(authority: u64, evidence: u64, day: u64, newest: u64) -> i64 {
    let recency = if day == 0 || newest == 0 {
        0
    } else {
        20i64 - (newest - day).min(20) as i64
    };
    authority.min(100) as i64 + evidence.min(10) as i64 * 4 + recency
}
pub fn memory_conflict_resolution_lines(conflicts: &[MemoryConflict]) -> Vec<String> {
    if conflicts.is_empty() {
        return vec![
            "agent-memory conflicts: no contradictory decisions recorded yet".into(),
            "  when two memories disagree they will be scored here by \
             authority, evidence and recency; unresolved conflicts block \
             reliance on their topic"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "agent-memory conflicts: {} contradiction(s) to resolve",
        conflicts.len()
    )];
    let (mut resolved, mut unresolved, mut duplicates) = (0usize, 0usize, 0usize);
    let mut topic_state: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for c in conflicts {
        let topic = if blank(&c.topic) { "<untopiced>" } else { c.topic.trim() };
        let entry = topic_state.entry(topic.to_ascii_lowercase()).or_default();
        let fingerprint = fnv1a(&format!("{topic}|{}|{}", c.claim_a, c.claim_b));
        if blank(&c.claim_a) || blank(&c.claim_b) || blank(&c.source_a) || blank(&c.source_b) {
            unresolved += 1;
            entry.1 += 1;
            lines.push(format!(
                "  UNRESOLVED {topic} ({fingerprint:016x}): claim or source missing; \
                 reliance blocked until both sides are attributable"
            ));
            continue;
        }
        if c.claim_a.trim().eq_ignore_ascii_case(c.claim_b.trim()) {
            duplicates += 1;
            lines.push(format!(
                "  DUPLICATE {topic}: both sources ({}, {}) assert the same claim; \
                 merge into one memory entry",
                c.source_a, c.source_b
            ));
            continue;
        }
        let newest = c.day_a.max(c.day_b);
        let score_a = ue534_score(c.authority_a, c.evidence_a, c.day_a, newest);
        let score_b = ue534_score(c.authority_b, c.evidence_b, c.day_b, newest);
        let margin = (score_a - score_b).abs();
        let authority_gap = (c.authority_a.min(100) as i64 - c.authority_b.min(100) as i64).abs();
        let evidence_free = c.evidence_a + c.evidence_b == 0 && authority_gap < 50;
        let winner_score = score_a.max(score_b);
        if margin < 15 || winner_score < 40 || evidence_free {
            unresolved += 1;
            entry.1 += 1;
            lines.push(format!(
                "  UNRESOLVED {topic} ({fingerprint:016x}): '{}' ({}, score {score_a}) vs \
                 '{}' ({}, score {score_b}); margin {margin} — {}; reliance on \
                 this topic is blocked pending human settlement",
                c.claim_a,
                c.source_a,
                c.claim_b,
                c.source_b,
                if evidence_free {
                    "neither side carries evidence"
                } else if winner_score < 40 {
                    "both sides too weak to trust"
                } else {
                    "too close to call deterministically"
                }
            ));
        } else {
            resolved += 1;
            entry.0 += 1;
            let (win_claim, win_source, lose_claim, lose_source) = if score_a > score_b {
                (&c.claim_a, &c.source_a, &c.claim_b, &c.source_b)
            } else {
                (&c.claim_b, &c.source_b, &c.claim_a, &c.source_a)
            };
            lines.push(format!(
                "  RESOLVED {topic}: '{}' ({win_source}) wins by margin {margin} \
                 (scores {score_a} vs {score_b}); superseded: '{}' ({lose_source}) \
                 — keep it marked superseded, never silently deleted",
                win_claim, lose_claim
            ));
        }
    }
    let blocked_topics: Vec<String> = topic_state
        .iter()
        .filter(|(_, (_, unres))| *unres > 0)
        .map(|(t, (res, unres))| format!("{t} ({unres} unresolved, {res} resolved)"))
        .collect();
    lines.push(format!(
        "verdict: {resolved} resolved, {unresolved} unresolved, {duplicates} duplicate(s); {}",
        if blocked_topics.is_empty() {
            "no topic is blocked; resolved winners may be relied on".to_string()
        } else {
            format!(
                "reliance blocked on {} topic(s): {}",
                blocked_topics.len(),
                blocked_topics.join(", ")
            )
        }
    ));
    lines
}

// UE-535 [flagship agentic RP-08] Dual-control intent checkpoint replay.
// Human and agent intent checkpoints are replayed in sequence order
// against the revision each actor actually saw; an agent checkpoint
// built on a revision the human has since moved past is a divergence,
// judged rebase (no/small file overlap) or replan (the human touched
// the agent's files), and stale agent work never advances the replay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntentCheckpoint {
    pub seq: u64,
    pub actor: String,
    pub intent: String,
    pub files: Vec<String>,
    pub base_rev: String,
    pub resulting_rev: String,
    pub approved: bool,
}
pub fn checkpoint_replay_lines(checkpoints: &[IntentCheckpoint]) -> Vec<String> {
    if checkpoints.is_empty() {
        return vec![
            "intent checkpoint replay: no human/agent checkpoints recorded yet".into(),
            "  checkpoint each human edit and agent plan with the revision \
             it was based on; replay here will surface where the agent's \
             plan went stale against human edits"
                .into(),
        ];
    }
    let input_ordered = checkpoints.windows(2).all(|w| w[0].seq <= w[1].seq);
    let mut ordered: Vec<&IntentCheckpoint> = checkpoints.iter().collect();
    ordered.sort_by(|a, b| a.seq.cmp(&b.seq).then(a.actor.cmp(&b.actor)));
    let mut seq_counts: BTreeMap<u64, usize> = BTreeMap::new();
    for c in checkpoints {
        *seq_counts.entry(c.seq).or_default() += 1;
    }
    let duplicate_seqs: Vec<String> = seq_counts
        .iter()
        .filter(|(_, n)| **n > 1)
        .map(|(s, n)| format!("seq {s} x{n}"))
        .collect();
    let (min_seq, max_seq) = (
        *seq_counts.keys().next().unwrap_or(&0),
        *seq_counts.keys().next_back().unwrap_or(&0),
    );
    let gaps: Vec<u64> = (min_seq..=max_seq).filter(|s| !seq_counts.contains_key(s)).collect();
    let mut lines = vec![format!(
        "intent checkpoint replay: {} checkpoint(s), seq {min_seq}..={max_seq}{}{}{}",
        checkpoints.len(),
        if input_ordered { "" } else { "; input out of order, replayed by seq" },
        if duplicate_seqs.is_empty() {
            String::new()
        } else {
            format!("; duplicate {}", duplicate_seqs.join(", "))
        },
        if gaps.is_empty() {
            String::new()
        } else {
            format!("; {} missing seq(s): {:?}", gaps.len(), &gaps[..gaps.len().min(8)])
        }
    )];
    let mut current_rev: Option<String> = None;
    let mut last_human: Option<(u64, BTreeSet<String>)> = None;
    let (mut human, mut agent, mut agent_approved) = (0usize, 0usize, 0usize);
    let (mut rebases, mut replans, mut halts, mut reviews) = (0usize, 0usize, 0usize, 0usize);
    let mut divergence_seqs: Vec<String> = Vec::new();
    for c in &ordered {
        let actor = c.actor.trim().to_ascii_lowercase();
        let files: BTreeSet<String> = c
            .files
            .iter()
            .filter(|f| !blank(f))
            .map(|f| f.trim().to_string())
            .collect();
        let mut issues: Vec<String> = Vec::new();
        if blank(&c.intent) {
            issues.push("intent text missing".into());
        }
        if blank(&c.base_rev) || blank(&c.resulting_rev) {
            issues.push("base/resulting revision missing".into());
        }
        if seq_counts.get(&c.seq).copied().unwrap_or(0) > 1 {
            issues.push("duplicate seq (replay order ambiguous)".into());
        }
        let stale_base = match &current_rev {
            Some(cur) => !blank(&c.base_rev) && c.base_rev.trim() != cur.as_str(),
            None => false,
        };
        let overlap: Vec<String> = match (&last_human, actor.as_str()) {
            (Some((_, human_files)), "agent") => {
                files.intersection(human_files).cloned().collect()
            }
            _ => Vec::new(),
        };
        match actor.as_str() {
            "human" => {
                human += 1;
                if stale_base {
                    issues.push(format!(
                        "human edit based on {} while replay was at {} (human edit wins)",
                        c.base_rev,
                        current_rev.as_deref().unwrap_or("?")
                    ));
                }
                last_human = Some((c.seq, files.clone()));
                if !blank(&c.resulting_rev) {
                    current_rev = Some(c.resulting_rev.trim().to_string());
                }
                lines.push(format!(
                    "  HUMAN seq {} '{}' on {} file(s): {} -> {}{}",
                    c.seq,
                    c.intent,
                    files.len(),
                    c.base_rev,
                    c.resulting_rev,
                    if issues.is_empty() {
                        String::new()
                    } else {
                        format!("; {}", issues.join("; "))
                    }
                ));
            }
            "agent" => {
                agent += 1;
                if c.approved {
                    agent_approved += 1;
                }
                let mut verdict = "CLEAN";
                if stale_base {
                    divergence_seqs.push(c.seq.to_string());
                    if overlap.len() >= 3 || (!files.is_empty() && overlap.len() == files.len()) {
                        replans += 1;
                        verdict = "REPLAN";
                        issues.push(format!(
                            "plan based on stale {} and human edits touched its file(s): {}",
                            c.base_rev,
                            overlap.join(", ")
                        ));
                    } else {
                        rebases += 1;
                        verdict = "REBASE";
                        issues.push(format!(
                            "plan based on stale {} (replay at {}){}",
                            c.base_rev,
                            current_rev.as_deref().unwrap_or("?"),
                            if overlap.is_empty() {
                                "; no file overlap with human edits".to_string()
                            } else {
                                format!("; small overlap: {}", overlap.join(", "))
                            }
                        ));
                    }
                }
                if !c.approved {
                    reviews += 1;
                    issues.push("agent checkpoint not approved".into());
                    if verdict == "CLEAN" {
                        verdict = "REVIEW";
                    }
                }
                if issues.iter().any(|i| i.contains("missing") || i.contains("duplicate")) {
                    halts += 1;
                    verdict = "HALT";
                }
                // Only clean/reviewed agent work on the current revision
                // advances the replay; stale work stays on its branch.
                if !stale_base && verdict != "HALT" && !blank(&c.resulting_rev) {
                    current_rev = Some(c.resulting_rev.trim().to_string());
                }
                lines.push(format!(
                    "  AGENT {verdict} seq {} '{}' on {} file(s): {} -> {}{}",
                    c.seq,
                    c.intent,
                    files.len(),
                    c.base_rev,
                    c.resulting_rev,
                    if issues.is_empty() {
                        String::new()
                    } else {
                        format!("; {}", issues.join("; "))
                    }
                ));
            }
            _ => {
                halts += 1;
                lines.push(format!(
                    "  HALT seq {}: unknown actor '{}'; checkpoint not replayed",
                    c.seq, c.actor
                ));
            }
        }
    }
    lines.push(format!(
        "verdict: replayed {human} human and {agent} agent checkpoint(s) \
         ({:.0}% of agent checkpoints approved); {} divergence(s) at seq [{}]; {}",
        pct(agent_approved as u64, agent as u64),
        divergence_seqs.len(),
        divergence_seqs.join(", "),
        if halts > 0 {
            format!("HALT — {halts} checkpoint(s) unreplayable; fix the record before trusting replay")
        } else if replans > 0 {
            format!("REPLAN — {replans} agent plan(s) stale against human edits to their own files")
        } else if rebases > 0 {
            format!("REBASE — {rebases} agent plan(s) on a stale revision, rebase before applying")
        } else if reviews > 0 {
            format!("REVIEW — {reviews} unapproved agent checkpoint(s) need approval")
        } else {
            "CLEAN — human and agent intent stayed in sync".to_string()
        }
    ));
    lines
}

#[cfg(test)]
mod tests_part3 {
    use super::super::*;

    fn snap(server: &str, baseline: bool, day: u64, tools: &[&str]) -> CapabilitySnapshot {
        CapabilitySnapshot {
            server: server.into(),
            is_baseline: baseline,
            captured_day: day,
            approved_by: "michael".into(),
            tools: tools.iter().map(|t| t.to_string()).collect(),
        }
    }

    #[test]
    fn ue531_zero_state_is_honest() {
        let lines = capability_drift_lines(&[]);
        assert!(lines[0].contains("no capability snapshots"));
    }

    #[test]
    fn ue531_new_write_tool_is_quarantined() {
        let lines = capability_drift_lines(&[
            snap("fs", true, 1, &["read_file|read|aaa", "list|read|bbb"]),
            snap("fs", false, 2, &["read_file|read|aaa", "list|read|ccc", "delete|execute|ddd"]),
            snap("orphan", false, 2, &["send|payment|eee"]),
        ]);
        let text = lines.join("\n");
        assert!(text.contains("QUARANTINE fs"), "{text}");
        assert!(text.contains("delete (new execute)"), "{text}");
        assert!(text.contains("no approved baseline"), "{text}");
        assert!(text.contains("send (payment)"), "{text}");
    }

    fn beat(task: &str, last_beat: u64, last_progress: u64, state: &str) -> TaskHeartbeat {
        TaskHeartbeat {
            task: task.into(),
            peer: "peer-1".into(),
            expected_interval_secs: 10,
            last_beat_secs_ago: last_beat,
            last_progress_secs_ago: last_progress,
            progress_pct: 40,
            beats_received: 90,
            beats_missed: 10,
            reconnect_attempts: 0,
            state: state.into(),
        }
    }

    #[test]
    fn ue532_zero_state_is_honest() {
        assert!(task_heartbeat_lines(&[])[0].contains("no streaming tasks"));
    }

    #[test]
    fn ue532_silent_and_stalled_tasks_escalate() {
        let mut silent = beat("gone", 500, 500, "reconnecting");
        silent.reconnect_attempts = 6;
        let lines = task_heartbeat_lines(&[
            beat("ok", 5, 20, "streaming"),
            beat("zombie", 5, 2000, "streaming"),
            silent,
        ]);
        let text = lines.join("\n");
        assert!(text.contains("HEALTHY ok"), "{text}");
        assert!(text.contains("STALLED zombie"), "{text}");
        assert!(text.contains("SILENT gone"), "{text}");
        assert!(text.contains("escalate 2 task(s)"), "{text}");
    }

    fn escrow(required: &[&str], presented: &[&str]) -> EscrowRelease {
        EscrowRelease {
            delegation: "d1".into(),
            delegate: "coder".into(),
            required_evidence: required.iter().map(|s| s.to_string()).collect(),
            presented_evidence: presented.iter().map(|s| s.to_string()).collect(),
            gates_passed: vec!["build".into()],
            gates_failed: vec![],
            amount_cents: 12_500,
            approver: "michael".into(),
            requested_day: 10,
            expires_day: 20,
            now_day: 12,
        }
    }

    #[test]
    fn ue533_zero_state_is_honest() {
        assert!(escrow_release_lines(&[])[0].contains("no escrow releases"));
    }

    #[test]
    fn ue533_partial_refused_full_released() {
        let partial = escrow_release_lines(&[escrow(&["diff", "tests"], &["diff"])]);
        let text = partial.join("\n");
        assert!(text.contains("PARTIAL REFUSED d1"), "{text}");
        assert!(text.contains("missing evidence: tests"), "{text}");
        assert!(text.contains("$0.00 of $125.00 held"), "{text}");
        let full = escrow_release_lines(&[escrow(&["diff"], &["diff", "extra-note"])]);
        assert!(full.join("\n").contains("RELEASE d1 to coder"), "{full:?}");
    }

    fn conflict(authority_a: u64, authority_b: u64, evidence_a: u64, evidence_b: u64) -> MemoryConflict {
        MemoryConflict {
            topic: "retry policy".into(),
            claim_a: "retry 3 times".into(),
            claim_b: "retry 5 times".into(),
            source_a: "human".into(),
            source_b: "agent".into(),
            authority_a,
            authority_b,
            day_a: 100,
            day_b: 100,
            evidence_a,
            evidence_b,
        }
    }

    #[test]
    fn ue534_zero_state_is_honest() {
        assert!(memory_conflict_resolution_lines(&[])[0].contains("no contradictory"));
    }

    #[test]
    fn ue534_clear_winner_supersedes_close_call_blocks() {
        let resolved = memory_conflict_resolution_lines(&[conflict(90, 30, 5, 0)]);
        let text = resolved.join("\n");
        assert!(text.contains("RESOLVED retry policy"), "{text}");
        assert!(text.contains("superseded: 'retry 5 times' (agent)"), "{text}");
        let close = memory_conflict_resolution_lines(&[conflict(60, 55, 2, 2)]);
        let text = close.join("\n");
        assert!(text.contains("UNRESOLVED retry policy"), "{text}");
        assert!(text.contains("reliance blocked on 1 topic(s)"), "{text}");
    }

    fn checkpoint(seq: u64, actor: &str, base: &str, result: &str, files: &[&str]) -> IntentCheckpoint {
        IntentCheckpoint {
            seq,
            actor: actor.into(),
            intent: format!("step {seq}"),
            files: files.iter().map(|s| s.to_string()).collect(),
            base_rev: base.into(),
            resulting_rev: result.into(),
            approved: true,
        }
    }

    #[test]
    fn ue535_zero_state_is_honest() {
        assert!(checkpoint_replay_lines(&[])[0].contains("no human/agent checkpoints"));
    }

    #[test]
    fn ue535_stale_agent_plan_diverges() {
        let lines = checkpoint_replay_lines(&[
            checkpoint(1, "human", "r1", "r2", &["src/a.rs"]),
            checkpoint(2, "agent", "r1", "r3", &["src/a.rs"]),
            checkpoint(3, "agent", "r1", "r4", &["src/b.rs", "src/c.rs"]),
        ]);
        let text = lines.join("\n");
        assert!(text.contains("AGENT REPLAN seq 2"), "{text}");
        assert!(text.contains("AGENT REBASE seq 3"), "{text}");
        assert!(text.contains("2 divergence(s) at seq [2, 3]"), "{text}");
    }
}
