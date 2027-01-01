//! UE round 27 (UE-521..UE-540): AI improvements only.
//! Custody/feed spines closing round-26 backlog: turn-outcome feed,
//! architecture edges, doc claims, approval capture writer, caller
//! extraction, mutation runner feed, context refresh, authority
//! receipts, MCP elicitation/cache/capability-drift, A2A heartbeats/
//! escrow, memory conflicts, checkpoint replay, test selection,
//! dependency migration verification, provider failover, warning
//! feed, legacy settings. AI proposes; these machines validate,
//! bound, price and gate. Nothing auto-applies or writes silently.

use std::collections::{BTreeMap, BTreeSet};

fn fnv1a(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn pct(part: u64, whole: u64) -> f64 {
    if whole == 0 { 0.0 } else { part as f64 * 100.0 / whole as f64 }
}

fn money(cents: u64) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

// UE-521 [flagship RP-05] Agent-loop turn outcome ingestion audit.
// The trajectory monitor is only as honest as its feed: this spine
// audits the ingested turn-outcome stream itself — sequence gaps,
// duplicates and out-of-order arrivals, unknown outcome kinds,
// verified-milestone rate and turns since the last verified milestone
// — so a stall verdict is never computed over a silently broken feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnOutcomeEvent {
    pub seq: u64,
    pub agent: String,
    pub kind: String,
    pub verified_milestone: bool,
    pub patch: String,
    pub cost_cents: u64,
    pub latency_ms: u64,
}
pub fn turn_outcome_feed_lines(events: &[TurnOutcomeEvent]) -> Vec<String> {
    if events.is_empty() {
        return vec![
            "turn outcome feed: no turn outcomes ingested yet".into(),
            "  each agent turn should append one sequenced outcome; gaps, \
             duplicates, unknown kinds and milestone drought will be audited here"
                .into(),
        ];
    }
    const KNOWN: [&str; 8] = [
        "progress",
        "milestone",
        "tool_call",
        "failure",
        "stall",
        "permission_wait",
        "replan",
        "done",
    ];
    let mut kind_counts: BTreeMap<String, u64> = BTreeMap::new();
    let mut agents: BTreeSet<&str> = BTreeSet::new();
    let mut seq_counts: BTreeMap<u64, u64> = BTreeMap::new();
    let (mut unknown, mut anonymous, mut milestones, mut verified) = (0u64, 0u64, 0u64, 0u64);
    let (mut cost_cents, mut latency_ms, mut max_latency) = (0u64, 0u64, 0u64);
    let mut unverified_milestones: Vec<u64> = Vec::new();
    for e in events {
        let kind = e.kind.trim().to_ascii_lowercase();
        *kind_counts.entry(kind.clone()).or_insert(0) += 1;
        *seq_counts.entry(e.seq).or_insert(0) += 1;
        if blank(&e.agent) {
            anonymous += 1;
        } else {
            agents.insert(e.agent.as_str());
        }
        if !KNOWN.contains(&kind.as_str()) {
            unknown += 1;
        }
        if kind == "milestone" {
            milestones += 1;
            if e.verified_milestone {
                verified += 1;
            } else {
                unverified_milestones.push(e.seq);
            }
        } else if e.verified_milestone {
            // A verified flag on a non-milestone turn is feed noise, not proof.
            unverified_milestones.push(e.seq);
        }
        cost_cents += e.cost_cents;
        latency_ms += e.latency_ms;
        max_latency = max_latency.max(e.latency_ms);
    }
    let duplicates: Vec<u64> = seq_counts
        .iter()
        .filter(|(_, n)| **n > 1)
        .map(|(seq, _)| *seq)
        .collect();
    let (min_seq, max_seq) = (
        *seq_counts.keys().next().unwrap_or(&0),
        *seq_counts.keys().next_back().unwrap_or(&0),
    );
    let expected = max_seq.saturating_sub(min_seq).saturating_add(1);
    let gap_count = expected.saturating_sub(seq_counts.len() as u64);
    let gaps: Vec<u64> = if expected <= 10_000 {
        (min_seq..=max_seq)
            .filter(|s| !seq_counts.contains_key(s))
            .take(12)
            .collect()
    } else {
        Vec::new()
    };
    let out_of_order: Vec<(u64, u64)> = events
        .windows(2)
        .filter(|w| w[1].seq < w[0].seq)
        .map(|w| (w[0].seq, w[1].seq))
        .collect();
    // Turns since the last verified milestone, in sequence order (arrival
    // order is exactly what this audit distrusts).
    let mut by_seq: Vec<&TurnOutcomeEvent> = events.iter().collect();
    by_seq.sort_by_key(|e| e.seq);
    let since_milestone = by_seq
        .iter()
        .rposition(|e| e.verified_milestone && e.kind.trim().eq_ignore_ascii_case("milestone"))
        .map(|i| by_seq.len() - 1 - i)
        .unwrap_or(by_seq.len());
    let kinds: Vec<String> = kind_counts
        .iter()
        .map(|(k, n)| format!("{k}={n}"))
        .collect();
    let fingerprint = fnv1a(
        &by_seq
            .iter()
            .map(|e| format!("{}:{}:{}", e.seq, e.agent, e.kind))
            .collect::<Vec<_>>()
            .join("|"),
    );
    let mut lines = vec![
        format!(
            "turn outcome feed: {} event(s) seq {min_seq}..={max_seq} from {} agent(s), \
             fingerprint {fingerprint:016x}",
            events.len(),
            agents.len()
        ),
        format!("  kinds: {}", kinds.join(", ")),
        format!(
            "  verified milestones {verified}/{milestones} ({:.1}% of milestones, \
             {:.1}% of turns); {since_milestone} turn(s) since last verified milestone",
            pct(verified, milestones),
            pct(verified, events.len() as u64)
        ),
        format!(
            "  cost {} total, latency avg {} ms, max {max_latency} ms",
            money(cost_cents),
            latency_ms / events.len() as u64
        ),
    ];
    if gap_count > 0 {
        lines.push(format!(
            "  GAP: {gap_count} sequence number(s) missing{} — turns were dropped \
             or never emitted; trajectory verdicts over this span are suspect",
            if gaps.is_empty() {
                String::new()
            } else {
                format!(
                    " (first: {})",
                    gaps.iter()
                        .map(u64::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        ));
    }
    if !duplicates.is_empty() {
        lines.push(format!(
            "  DUPLICATE: seq {} ingested more than once — dedupe by (agent, seq) \
             before counting progress",
            duplicates
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !out_of_order.is_empty() {
        lines.push(format!(
            "  OUT-OF-ORDER: {} arrival inversion(s), first {} -> {}",
            out_of_order.len(),
            out_of_order[0].0,
            out_of_order[0].1
        ));
    }
    if unknown > 0 || anonymous > 0 || !unverified_milestones.is_empty() {
        lines.push(format!(
            "  SUSPECT: {unknown} unknown-kind, {anonymous} anonymous-agent, \
             {} milestone claim(s) without verification (seq {})",
            unverified_milestones.len(),
            unverified_milestones
                .iter()
                .take(8)
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let health = if gap_count > 0 || !duplicates.is_empty() {
        "BROKEN — repair ingestion before trusting stall/progress verdicts"
    } else if unknown > 0 || anonymous > 0 || !out_of_order.is_empty() {
        "DEGRADED — usable, but producer contract violations need fixing"
    } else if since_milestone >= 20 {
        "HEALTHY FEED, STALLED TRAJECTORY — no verified milestone in 20+ turns"
    } else {
        "HEALTHY"
    };
    lines.push(format!("verdict: feed {health}"));
    lines
}

// UE-522 [flagship RP-02] Architecture edge extraction from the workspace
// index. Module dependency edges are aggregated into coupling, forbidden
// boundary directions are named as violations, dependency cycles are
// found by mutual reachability (strongly connected groups), and fan-in /
// fan-out hotspots show where the architecture actually concentrates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchitectureEdge {
    pub from_module: String,
    pub to_module: String,
    pub edge_kind: String,
    pub references: u64,
    pub forbidden_direction: bool,
}
pub fn architecture_edge_lines(edges: &[ArchitectureEdge]) -> Vec<String> {
    if edges.is_empty() {
        return vec![
            "architecture edges: no module edges extracted from the index yet".into(),
            "  index imports/calls between modules; coupling, boundary \
             violations, cycles and hotspots will be audited here"
                .into(),
        ];
    }
    // Aggregate parallel edges (same pair, several kinds) into one coupling.
    let mut pair_refs: BTreeMap<(&str, &str), u64> = BTreeMap::new();
    let mut modules: BTreeSet<&str> = BTreeSet::new();
    let mut violations: Vec<String> = Vec::new();
    let mut self_edges = 0u64;
    let mut blank_edges = 0u64;
    for e in edges {
        if blank(&e.from_module) || blank(&e.to_module) {
            blank_edges += 1;
            continue;
        }
        modules.insert(e.from_module.as_str());
        modules.insert(e.to_module.as_str());
        if e.from_module == e.to_module {
            self_edges += 1;
            continue;
        }
        *pair_refs
            .entry((e.from_module.as_str(), e.to_module.as_str()))
            .or_insert(0) += e.references.max(1);
        if e.forbidden_direction {
            violations.push(format!(
                "{} -> {} ({} x{})",
                e.from_module,
                e.to_module,
                if blank(&e.edge_kind) {
                    "edge"
                } else {
                    e.edge_kind.trim()
                },
                e.references.max(1)
            ));
        }
    }
    violations.sort();
    violations.dedup();
    let mut fan_out: BTreeMap<&str, (u64, u64)> = BTreeMap::new(); // (modules, refs)
    let mut fan_in: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    let mut adjacency: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for ((from, to), refs) in &pair_refs {
        let out = fan_out.entry(from).or_insert((0, 0));
        out.0 += 1;
        out.1 += refs;
        let inn = fan_in.entry(to).or_insert((0, 0));
        inn.0 += 1;
        inn.1 += refs;
        adjacency.entry(from).or_default().insert(to);
    }
    // Reachability per module, then group mutually reachable modules:
    // each group of >1 is a named dependency cycle.
    let reach = |start: &str| -> BTreeSet<&str> {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut stack: Vec<&str> = adjacency
            .get(start)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        while let Some(m) = stack.pop() {
            if seen.insert(m) {
                if let Some(next) = adjacency.get(m) {
                    stack.extend(next.iter().copied());
                }
            }
        }
        seen
    };
    let reaches: BTreeMap<&str, BTreeSet<&str>> =
        modules.iter().map(|m| (*m, reach(m))).collect();
    let mut grouped: BTreeSet<&str> = BTreeSet::new();
    let mut cycles: Vec<Vec<&str>> = Vec::new();
    for m in &modules {
        if grouped.contains(m) || !reaches[m].contains(m) {
            continue;
        }
        let group: Vec<&str> = modules
            .iter()
            .copied()
            .filter(|other| {
                *other == *m || (reaches[m].contains(other) && reaches[other].contains(m))
            })
            .collect();
        grouped.extend(group.iter().copied());
        cycles.push(group);
    }
    let hotspot = |fan: &BTreeMap<&str, (u64, u64)>| -> Vec<String> {
        let mut ranked: Vec<(&str, u64, u64)> =
            fan.iter().map(|(m, (n, r))| (*m, *n, *r)).collect();
        ranked.sort_by(|a, b| b.2.cmp(&a.2).then(b.1.cmp(&a.1)).then(a.0.cmp(b.0)));
        ranked
            .iter()
            .take(3)
            .map(|(m, n, r)| format!("{m} ({n} module(s), {r} ref(s))"))
            .collect()
    };
    let total_refs: u64 = pair_refs.values().sum();
    let possible = (modules.len() as u64).saturating_mul(modules.len().saturating_sub(1) as u64);
    let mut lines = vec![
        format!(
            "architecture edges: {} edge(s) over {} module(s), {} distinct pair(s), \
             {total_refs} reference(s), coupling density {:.1}%",
            edges.len(),
            modules.len(),
            pair_refs.len(),
            pct(pair_refs.len() as u64, possible)
        ),
        format!("  fan-out hotspots: {}", hotspot(&fan_out).join("; ")),
        format!("  fan-in hotspots: {}", hotspot(&fan_in).join("; ")),
    ];
    if self_edges > 0 || blank_edges > 0 {
        lines.push(format!(
            "  index noise: {self_edges} self-edge(s), {blank_edges} blank-endpoint \
             edge(s) excluded from coupling"
        ));
    }
    for cycle in &cycles {
        lines.push(format!(
            "  CYCLE: {} mutually depend — break one direction or merge the boundary",
            cycle.join(" <-> ")
        ));
    }
    for v in violations.iter().take(10) {
        lines.push(format!("  BOUNDARY VIOLATION: {v} crosses a forbidden direction"));
    }
    if violations.len() > 10 {
        lines.push(format!(
            "  ... and {} more boundary violation(s)",
            violations.len() - 10
        ));
    }
    let verdict = if !violations.is_empty() && !cycles.is_empty() {
        "architecture drifting — violations and cycles both present"
    } else if !violations.is_empty() {
        "boundary violations present — conform or amend the boundary rule"
    } else if !cycles.is_empty() {
        "no violations, but dependency cycles entangle the modules named above"
    } else {
        "clean — acyclic, no forbidden directions"
    };
    lines.push(format!("verdict: {verdict}"));
    lines
}

// UE-523 [RP-03] Doc-claim extraction audit. Documentation makes claims;
// each claim must link to code evidence at a pinned revision and carry
// verification, or it is exactly the drift living documentation exists
// to catch. Coverage is reported per doc so the worst doc is obvious.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocClaim {
    pub id: String,
    pub doc: String,
    pub claim: String,
    pub evidence_file: String,
    pub evidence_rev: String,
    pub current_rev: String,
    pub verified: bool,
}
pub fn doc_claim_lines(claims: &[DocClaim]) -> Vec<String> {
    if claims.is_empty() {
        return vec![
            "doc claims: no documentation claims extracted yet".into(),
            "  extract claims from docs and link each to code evidence at a \
             pinned revision; unverified and stale claims will fail here"
                .into(),
        ];
    }
    // doc -> (total, sound); a claim is sound only when verified, linked
    // to evidence, and pinned at the current revision.
    let mut per_doc: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    let mut seen_claims: BTreeMap<u64, &str> = BTreeMap::new();
    let (mut sound, mut unverified, mut stale, mut unlinked, mut duplicates) =
        (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut problems: Vec<String> = Vec::new();
    for c in claims {
        let doc = if blank(&c.doc) { "<unnamed doc>" } else { c.doc.trim() };
        let entry = per_doc.entry(doc).or_insert((0, 0));
        entry.0 += 1;
        let mut issues: Vec<&str> = Vec::new();
        if blank(&c.claim) {
            issues.push("empty claim text");
        }
        if blank(&c.evidence_file) {
            unlinked += 1;
            issues.push("no code evidence linked");
        }
        if blank(&c.evidence_rev) || blank(&c.current_rev) {
            stale += 1;
            issues.push("evidence revision unpinned/unknown");
        } else if c.evidence_rev != c.current_rev {
            stale += 1;
            issues.push("stale: evidence moved since verification");
        }
        if !c.verified {
            unverified += 1;
            issues.push("never verified against the code");
        }
        let key = fnv1a(&format!(
            "{}|{}",
            doc,
            c.claim.trim().to_ascii_lowercase()
        ));
        if let Some(first) = seen_claims.get(&key) {
            duplicates += 1;
            issues.push("duplicate claim");
            let _ = first;
        } else {
            seen_claims.insert(key, c.id.as_str());
        }
        if issues.is_empty() {
            sound += 1;
            per_doc.entry(doc).or_insert((0, 0)).1 += 1;
        } else {
            problems.push(format!(
                "  CLAIM {} in {doc}: {} — \"{}\"",
                if blank(&c.id) { "<unnamed>" } else { c.id.trim() },
                issues.join("; "),
                c.claim.trim().chars().take(72).collect::<String>()
            ));
        }
    }
    let mut docs: Vec<(&str, u64, u64)> =
        per_doc.iter().map(|(d, (t, s))| (*d, *t, *s)).collect();
    docs.sort_by(|a, b| {
        pct(a.2, a.1)
            .partial_cmp(&pct(b.2, b.1))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.1.cmp(&a.1))
    });
    let mut lines = vec![format!(
        "doc claims: {} claim(s) in {} doc(s), {sound} sound ({:.1}%), \
         {unverified} unverified, {stale} stale/unpinned, {unlinked} unlinked, \
         {duplicates} duplicate(s)",
        claims.len(),
        per_doc.len(),
        pct(sound, claims.len() as u64)
    )];
    for (doc, total, ok) in &docs {
        lines.push(format!(
            "  {doc}: {ok}/{total} sound ({:.1}%){}",
            pct(*ok, *total),
            if *ok == *total {
                " — fully evidenced"
            } else if *ok == 0 {
                " — NO claim in this doc is currently evidenced"
            } else {
                ""
            }
        ));
    }
    lines.extend(problems.into_iter().take(12));
    let verdict = if sound == claims.len() as u64 {
        "documentation fully evidenced at current revisions"
    } else if sound == 0 {
        "documentation unevidenced — treat every claim as suspect"
    } else if pct(sound, claims.len() as u64) < 50.0 {
        "majority of claims unverified/stale — re-verify before trusting the docs"
    } else {
        "mostly evidenced — clear the named claims to close the drift"
    };
    lines.push(format!("verdict: {verdict}"));
    lines
}

// UE-524 [flagship RP-08] Approval capture writer plan. Persisting an
// approval capture must be atomic (temp file, fsync, rename, fsync dir)
// and complete (hash + approver + scope), or a crash leaves a torn or
// anonymous approval that later vouches for a diff nobody approved.
// This spine only PLANS the write and names refusal conditions; it
// never writes anything itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalCaptureWrite {
    pub patch: String,
    pub hash: String,
    pub approver: String,
    pub scope_files: Vec<String>,
    pub target_path: String,
    pub temp_path: String,
    pub existing_hash: String,
    pub overwrite_approved: bool,
}
pub fn approval_capture_write_lines(writes: &[ApprovalCaptureWrite]) -> Vec<String> {
    if writes.is_empty() {
        return vec![
            "approval capture writer: no capture writes planned yet".into(),
            "  plan each approval persist as temp-write/fsync/rename with hash, \
             approver and scope complete; incomplete plans will be refused here"
                .into(),
        ];
    }
    let parent: fn(&str) -> &str = |p: &str| -> &str {
        p.trim()
            .rsplit_once('/')
            .map(|(dir, _)| dir)
            .unwrap_or("")
    };
    let mut lines = vec![format!(
        "approval capture writer: {} write(s) planned (plan only — nothing written)",
        writes.len()
    )];
    let (mut ready, mut refused) = (0usize, 0usize);
    for w in writes {
        let hash = w.hash.trim();
        let mut refusals: Vec<String> = Vec::new();
        if blank(&w.patch) {
            refusals.push("patch id missing".into());
        }
        if hash.is_empty() || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            refusals.push("hash missing or non-hex".into());
        } else if hash.len() < 32 {
            refusals.push(format!("hash too weak ({} hex chars, need >= 32)", hash.len()));
        }
        if blank(&w.approver) {
            refusals.push("approver missing (anonymous capture)".into());
        }
        let scope: BTreeSet<&str> = w
            .scope_files
            .iter()
            .map(|f| f.trim())
            .filter(|f| !f.is_empty())
            .collect();
        if scope.is_empty() {
            refusals.push("approved scope empty".into());
        }
        if scope.len() != w.scope_files.len() {
            refusals.push("scope contains blank/duplicate entries".into());
        }
        if blank(&w.target_path) || blank(&w.temp_path) {
            refusals.push("target/temp path missing".into());
        } else if w.temp_path.trim() == w.target_path.trim() {
            refusals.push("temp path equals target (rename would not be atomic)".into());
        } else if parent(&w.temp_path) != parent(&w.target_path) {
            refusals.push(
                "temp file not a sibling of target (cross-filesystem rename risk)".into(),
            );
        }
        let existing = w.existing_hash.trim();
        if !existing.is_empty() && existing != hash && !w.overwrite_approved {
            refusals.push(format!(
                "target already holds capture {}… and overwrite is not approved",
                existing.chars().take(12).collect::<String>()
            ));
        }
        if !refusals.is_empty() {
            refused += 1;
            lines.push(format!(
                "  REFUSE {}: {}",
                if blank(&w.patch) {
                    "<unnamed>"
                } else {
                    w.patch.trim()
                },
                refusals.join("; ")
            ));
            continue;
        }
        ready += 1;
        let fingerprint = fnv1a(&format!(
            "{}|{}|{}|{}",
            w.patch,
            hash,
            w.approver,
            scope.iter().copied().collect::<Vec<_>>().join(",")
        ));
        lines.push(format!(
            "  PLAN {} fingerprint {fingerprint:016x}: hash {}… by {}, scope {} file(s)",
            w.patch.trim(),
            &hash[..hash.len().min(12)],
            w.approver.trim(),
            scope.len()
        ));
        for (i, step) in [
            format!("write capture JSON to temp {}", w.temp_path.trim()),
            "fsync temp file (contents durable before the name moves)".into(),
            format!(
                "rename temp -> {} (atomic replace{})",
                w.target_path.trim(),
                if existing.is_empty() {
                    ""
                } else {
                    ", superseding the approved prior capture"
                }
            ),
            format!(
                "fsync directory {} (rename itself durable)",
                if parent(&w.target_path).is_empty() {
                    "."
                } else {
                    parent(&w.target_path)
                }
            ),
            "re-read target and verify hash + approver + scope round-trip".into(),
        ]
        .iter()
        .enumerate()
        {
            lines.push(format!("    {}. {step}", i + 1));
        }
    }
    lines.push(format!(
        "verdict: {ready} plan(s) ready, {refused} refused — refused captures \
         must be completed/re-approved, never force-written"
    ));
    lines
}

// UE-525 [flagship RP-02] Blast-radius caller/test extraction feed. For a
// changed symbol, extracted callers, tests and dependent types are
// ranked by distance and risk so review starts where breakage is most
// likely; callers with no covering test are flagged by name, because
// they are the blast radius nobody will hear explode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallerEdge {
    pub symbol: String,
    pub caller: String,
    pub file: String,
    pub distance: u64,
    pub kind: String,
    pub risk: u64,
    pub has_test: bool,
}
pub fn caller_extraction_lines(edges: &[CallerEdge]) -> Vec<String> {
    if edges.is_empty() {
        return vec![
            "caller extraction: no caller/test edges extracted yet".into(),
            "  extract callers, tests and dependent types for a changed symbol; \
             they will be ranked by distance and risk here, untested first"
                .into(),
        ];
    }
    // Dedupe exact edges; the same caller via two paths keeps the
    // shortest distance and highest risk (worst case wins).
    let mut merged: BTreeMap<(String, String, String), CallerEdge> = BTreeMap::new();
    let mut invalid = 0u64;
    for e in edges {
        if blank(&e.symbol) || blank(&e.caller) {
            invalid += 1;
            continue;
        }
        let key = (
            e.symbol.trim().to_string(),
            e.caller.trim().to_string(),
            e.kind.trim().to_ascii_lowercase(),
        );
        merged
            .entry(key)
            .and_modify(|old| {
                old.distance = old.distance.min(e.distance);
                old.risk = old.risk.max(e.risk);
                old.has_test = old.has_test || e.has_test;
            })
            .or_insert_with(|| e.clone());
    }
    let kind_weight = |kind: &str| -> i64 {
        match kind.trim().to_ascii_lowercase().as_str() {
            "caller" => 30,
            "type" => 20,
            "test" => 5,
            _ => 10,
        }
    };
    // Score: risk dominates, proximity next, untested callers boosted —
    // they need eyes precisely because no test will speak for them.
    let score = |e: &CallerEdge| -> i64 {
        let risk = e.risk.min(100) as i64;
        let proximity = 40i64.saturating_sub((e.distance as i64).saturating_mul(10));
        let untested = if !e.has_test && e.kind.eq_ignore_ascii_case("caller") {
            25
        } else {
            0
        };
        risk + proximity.max(0) + kind_weight(&e.kind) + untested
    };
    let mut ranked: Vec<&CallerEdge> = merged.values().collect();
    ranked.sort_by(|a, b| {
        score(b)
            .cmp(&score(a))
            .then(a.distance.cmp(&b.distance))
            .then(a.caller.cmp(&b.caller))
    });
    let symbols: BTreeSet<&str> = ranked.iter().map(|e| e.symbol.trim()).collect();
    let callers: Vec<&&CallerEdge> = ranked
        .iter()
        .filter(|e| e.kind.eq_ignore_ascii_case("caller"))
        .collect();
    let tests = ranked
        .iter()
        .filter(|e| e.kind.eq_ignore_ascii_case("test"))
        .count();
    let types = ranked
        .iter()
        .filter(|e| e.kind.eq_ignore_ascii_case("type"))
        .count();
    let untested: Vec<&&CallerEdge> = callers.iter().copied().filter(|e| !e.has_test).collect();
    let direct = callers.iter().filter(|e| e.distance <= 1).count();
    let over_risk = ranked.iter().filter(|e| e.risk > 100).count();
    let mut lines = vec![
        format!(
            "caller extraction: {} edge(s) for {} symbol(s) ({} after dedupe{}): \
             {} caller(s) ({direct} direct), {tests} test(s), {types} type(s)",
            edges.len(),
            symbols.len(),
            ranked.len(),
            if invalid > 0 {
                format!(", {invalid} invalid dropped")
            } else {
                String::new()
            },
            callers.len()
        ),
        format!(
            "  caller test coverage {}/{} ({:.1}%){}",
            callers.len() - untested.len(),
            callers.len(),
            pct((callers.len() - untested.len()) as u64, callers.len() as u64),
            if over_risk > 0 {
                format!("; note {over_risk} risk score(s) clamped from >100")
            } else {
                String::new()
            }
        ),
    ];
    for e in ranked.iter().take(12) {
        lines.push(format!(
            "  [score {}] {} {} (distance {}, risk {}) in {}{}",
            score(e),
            e.kind.trim().to_ascii_lowercase(),
            e.caller.trim(),
            e.distance,
            e.risk.min(100),
            if blank(&e.file) { "<unknown file>" } else { e.file.trim() },
            if !e.has_test && e.kind.eq_ignore_ascii_case("caller") {
                " — UNTESTED CALLER"
            } else {
                ""
            }
        ));
    }
    if ranked.len() > 12 {
        lines.push(format!(
            "  ... and {} lower-ranked edge(s)",
            ranked.len() - 12
        ));
    }
    let verdict = if callers.is_empty() {
        "no callers extracted — symbol is dead, entry-point, or extraction is blind"
    } else if untested.len() == callers.len() {
        "every caller untested — blast radius is unguarded, add tests before changing"
    } else if !untested.is_empty() {
        "review untested callers first, then run the extracted tests"
    } else {
        "all callers test-covered — run the extracted tests to verify the change"
    };
    lines.push(format!("verdict: {verdict}"));
    lines
}

#[cfg(test)]
mod tests_part1 {
    use super::*;

    fn turn(seq: u64, kind: &str, verified: bool) -> TurnOutcomeEvent {
        TurnOutcomeEvent {
            seq,
            agent: "root".into(),
            kind: kind.into(),
            verified_milestone: verified,
            patch: String::new(),
            cost_cents: 10,
            latency_ms: 100,
        }
    }

    #[test]
    fn turn_feed_flags_gaps_duplicates_and_milestone_drought() {
        let events = vec![
            turn(1, "progress", false),
            turn(2, "milestone", true),
            turn(2, "progress", false),
            turn(5, "mystery", false),
        ];
        let text = turn_outcome_feed_lines(&events).join("\n");
        assert!(text.contains("GAP: 2 sequence"), "{text}");
        assert!(text.contains("DUPLICATE: seq 2"), "{text}");
        assert!(text.contains("1 unknown-kind"), "{text}");
        assert!(text.contains("BROKEN"), "{text}");
        assert!(turn_outcome_feed_lines(&[])[0].contains("no turn outcomes"));
    }

    #[test]
    fn turn_feed_healthy_when_contiguous_and_verified() {
        let events = vec![turn(1, "progress", false), turn(2, "milestone", true)];
        let text = turn_outcome_feed_lines(&events).join("\n");
        assert!(text.contains("verified milestones 1/1 (100.0%"), "{text}");
        assert!(text.contains("0 turn(s) since"), "{text}");
        assert!(text.contains("HEALTHY"), "{text}");
    }

    fn arch(from: &str, to: &str, forbidden: bool) -> ArchitectureEdge {
        ArchitectureEdge {
            from_module: from.into(),
            to_module: to.into(),
            edge_kind: "import".into(),
            references: 3,
            forbidden_direction: forbidden,
        }
    }

    #[test]
    fn architecture_names_cycles_and_violations() {
        let edges = vec![
            arch("core", "ui", true),
            arch("ui", "core", false),
            arch("app", "core", false),
        ];
        let text = architecture_edge_lines(&edges).join("\n");
        assert!(text.contains("CYCLE: core <-> ui"), "{text}");
        assert!(text.contains("BOUNDARY VIOLATION: core -> ui"), "{text}");
        assert!(text.contains("fan-in hotspots: core"), "{text}");
    }

    #[test]
    fn architecture_clean_dag_and_zero_state() {
        let edges = vec![arch("app", "core", false), arch("core", "util", false)];
        let text = architecture_edge_lines(&edges).join("\n");
        assert!(text.contains("clean — acyclic"), "{text}");
        assert!(architecture_edge_lines(&[])[0].contains("no module edges"));
    }

    fn claim(id: &str, verified: bool, rev: &str) -> DocClaim {
        DocClaim {
            id: id.into(),
            doc: "README.md".into(),
            claim: format!("claim {id}"),
            evidence_file: "src/lib.rs".into(),
            evidence_rev: rev.into(),
            current_rev: "abc".into(),
            verified,
        }
    }

    #[test]
    fn doc_claims_split_sound_unverified_and_stale() {
        let claims = vec![
            claim("c1", true, "abc"),
            claim("c2", false, "abc"),
            claim("c3", true, "old"),
        ];
        let text = doc_claim_lines(&claims).join("\n");
        assert!(text.contains("1 sound (33.3%)"), "{text}");
        assert!(text.contains("README.md: 1/3 sound"), "{text}");
        assert!(text.contains("majority of claims"), "{text}");
    }

    #[test]
    fn doc_claims_zero_state_and_unlinked() {
        assert!(doc_claim_lines(&[])[0].contains("no documentation claims"));
        let mut c = claim("c1", true, "abc");
        c.evidence_file = String::new();
        let text = doc_claim_lines(&[c]).join("\n");
        assert!(text.contains("no code evidence linked"), "{text}");
        assert!(text.contains("unevidenced"), "{text}");
    }

    fn write_plan() -> ApprovalCaptureWrite {
        ApprovalCaptureWrite {
            patch: "p1".into(),
            hash: "0123456789abcdef0123456789abcdef".into(),
            approver: "michael".into(),
            scope_files: vec!["src/lib.rs".into()],
            target_path: ".term-ed/approvals/p1.json".into(),
            temp_path: ".term-ed/approvals/.p1.tmp".into(),
            existing_hash: String::new(),
            overwrite_approved: false,
        }
    }

    #[test]
    fn capture_write_plan_is_atomic_and_complete() {
        let text = approval_capture_write_lines(&[write_plan()]).join("\n");
        assert!(text.contains("PLAN p1"), "{text}");
        assert!(text.contains("fsync temp file"), "{text}");
        assert!(text.contains("rename temp ->"), "{text}");
        assert!(text.contains("1 plan(s) ready, 0 refused"), "{text}");
    }

    #[test]
    fn capture_write_refuses_anonymous_and_unapproved_overwrite() {
        let mut w = write_plan();
        w.approver = String::new();
        w.existing_hash = "ffffffffffffffffffffffffffffffff".into();
        w.temp_path = "elsewhere/.p1.tmp".into();
        let text = approval_capture_write_lines(&[w]).join("\n");
        assert!(text.contains("REFUSE p1"), "{text}");
        assert!(text.contains("anonymous capture"), "{text}");
        assert!(text.contains("overwrite is not approved"), "{text}");
        assert!(text.contains("not a sibling"), "{text}");
        assert!(approval_capture_write_lines(&[])[0].contains("no capture writes"));
    }

    fn caller(name: &str, kind: &str, distance: u64, risk: u64, tested: bool) -> CallerEdge {
        CallerEdge {
            symbol: "parse".into(),
            caller: name.into(),
            file: "src/main.rs".into(),
            distance,
            kind: kind.into(),
            risk,
            has_test: tested,
        }
    }

    #[test]
    fn caller_extraction_ranks_untested_direct_caller_first() {
        let edges = vec![
            caller("far_tested", "caller", 3, 90, true),
            caller("near_untested", "caller", 1, 80, false),
            caller("parse_test", "test", 1, 10, true),
        ];
        let text = caller_extraction_lines(&edges).join("\n");
        let near = text.find("near_untested").unwrap();
        let far = text.find("far_tested").unwrap();
        assert!(near < far, "{text}");
        assert!(text.contains("UNTESTED CALLER"), "{text}");
        assert!(text.contains("coverage 1/2 (50.0%)"), "{text}");
    }

    #[test]
    fn caller_extraction_dedupes_and_zero_state() {
        let edges = vec![
            caller("a", "caller", 2, 10, false),
            caller("a", "caller", 1, 50, true),
        ];
        let text = caller_extraction_lines(&edges).join("\n");
        assert!(text.contains("(1 after dedupe)"), "{text}");
        assert!(text.contains("all callers test-covered"), "{text}");
        assert!(caller_extraction_lines(&[])[0].contains("no caller/test edges"));
    }
}

// UE-526 [RP-03] Mutation runner feed audit. A mutation score is only
// evidence when the feed is complete: every changed file mutated, every
// mutant outcome classified, and no mutant flipping killed/survived
// between runs (flaky mutants prove nothing about the patch). Timeout
// and error outcomes are excluded from the score but named, never
// silently counted as kills.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutantResult {
    pub mutant: String,
    pub file: String,
    pub outcome: String, // killed | survived | timeout | error
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationRun {
    pub run_id: String,
    pub patch: String,
    pub changed_files: Vec<String>,
    pub results: Vec<MutantResult>,
}
pub fn mutation_runner_lines(runs: &[MutationRun]) -> Vec<String> {
    if runs.is_empty() {
        return vec![
            "mutation runner: no mutation runs recorded yet".into(),
            "  run mutants against the changed files; killed/survived/timeout/error, \
             flaky mutants and uncovered changed files will be audited here"
                .into(),
        ];
    }
    let mut lines = vec![format!("mutation runner: {} run(s) audited", runs.len())];
    let (mut killed, mut survived, mut timeout, mut error, mut unknown) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut outcomes: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut uncovered: BTreeSet<String> = BTreeSet::new();
    let mut problems: Vec<String> = Vec::new();
    for run in runs {
        let (mut k, mut s, mut t, mut e) = (0u64, 0u64, 0u64, 0u64);
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let changed: BTreeSet<&str> = run.changed_files.iter().map(String::as_str).collect();
        let mut mutated_files: BTreeSet<&str> = BTreeSet::new();
        for r in &run.results {
            if blank(&r.mutant) || !seen.insert(r.mutant.as_str()) {
                problems.push(format!("run {}: blank or duplicate mutant id '{}'", run.run_id, r.mutant));
                continue;
            }
            mutated_files.insert(r.file.as_str());
            if !changed.contains(r.file.as_str()) {
                problems.push(format!(
                    "run {}: mutant {} is in {}, not a changed file (feed/patch mismatch)",
                    run.run_id, r.mutant, r.file
                ));
            }
            match r.outcome.trim().to_ascii_lowercase().as_str() {
                "killed" => { k += 1; outcomes.entry(&r.mutant).or_default().insert("killed"); }
                "survived" => { s += 1; outcomes.entry(&r.mutant).or_default().insert("survived"); }
                "timeout" => { t += 1; outcomes.entry(&r.mutant).or_default().insert("timeout"); }
                "error" => { e += 1; outcomes.entry(&r.mutant).or_default().insert("error"); }
                other => {
                    unknown += 1;
                    problems.push(format!("run {}: mutant {} has unclassified outcome '{other}'", run.run_id, r.mutant));
                }
            }
        }
        for f in &changed {
            if !mutated_files.contains(f) {
                uncovered.insert((*f).to_string());
            }
        }
        if run.results.is_empty() {
            problems.push(format!("run {}: empty feed (no mutants reported)", run.run_id));
        }
        killed += k; survived += s; timeout += t; error += e;
        lines.push(format!(
            "  run {} patch {}: {k} killed, {s} survived, {t} timeout, {e} error; \
             score {:.1}% of {} decisive mutant(s), {}/{} changed file(s) mutated",
            if blank(&run.run_id) { "<unnamed>" } else { &run.run_id },
            if blank(&run.patch) { "<unnamed>" } else { &run.patch },
            pct(k, k + s), k + s,
            changed.iter().filter(|f| mutated_files.contains(*f)).count(), changed.len()
        ));
    }
    let flaky: Vec<&str> = outcomes.iter()
        .filter(|(_, o)| o.contains("killed") && o.contains("survived"))
        .map(|(m, _)| *m).collect();
    let unstable: Vec<&str> = outcomes.iter()
        .filter(|(_, o)| o.len() > 1 && !(o.contains("killed") && o.contains("survived")))
        .map(|(m, _)| *m).collect();
    if !flaky.is_empty() {
        lines.push(format!(
            "  FLAKY: {} mutant(s) both killed and survived across runs (prove nothing): {}",
            flaky.len(), flaky.join(", ")
        ));
    }
    if !unstable.is_empty() {
        lines.push(format!("  unstable outcomes (timeout/error variance): {}", unstable.join(", ")));
    }
    if !uncovered.is_empty() {
        lines.push(format!(
            "  INCOMPLETE FEED: {} changed file(s) never mutated: {}",
            uncovered.len(), uncovered.iter().cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    for p in &problems {
        lines.push(format!("  PROBLEM: {p}"));
    }
    let decisive = killed + survived;
    lines.push(format!(
        "verdict: {:.1}% killed ({killed}/{decisive} decisive, {timeout} timeout, {error} error, \
         {unknown} unclassified excluded); {} flaky mutant(s) — {}",
        pct(killed, decisive), flaky.len(),
        if decisive == 0 {
            "no decisive mutants, score is meaningless"
        } else if !uncovered.is_empty() || !flaky.is_empty() || !problems.is_empty() {
            "feed incomplete or flaky, do not gate PatchProof on this score yet"
        } else if survived > 0 {
            "feed complete; surviving mutants are real test gaps to close"
        } else {
            "feed complete and every decisive mutant killed"
        }
    ));
    lines
}

// UE-527 [RP-02] Stale-context refresh planner. Refreshing everything
// stale blows the token budget; refreshing in file order wastes it.
// This planner orders stale items by value per refresh token, never
// refreshes a dependent before its source, cascades drops (a dependent
// of a dropped source is dropped, named), and names every item the
// budget leaves behind instead of silently keeping it stale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextRefresh {
    pub id: String,
    pub depends_on: Vec<String>,
    pub value: u64,          // expected information value, planner units
    pub refresh_tokens: u64, // token cost to re-derive this item
    pub stale: bool,
    pub token_budget: u64,   // total refresh budget (same on every item)
}
pub fn context_refresh_lines(items: &[ContextRefresh]) -> Vec<String> {
    if items.is_empty() {
        return vec![
            "context refresh: no context items registered yet".into(),
            "  register stale claims with value, refresh cost and dependencies; \
             a budgeted refresh order will be planned here"
                .into(),
        ];
    }
    let budget = items.iter().map(|i| i.token_budget).max().unwrap_or(0);
    let mut lines = vec![format!(
        "context refresh: {} item(s), {} stale, budget {budget} token(s)",
        items.len(), items.iter().filter(|i| i.stale).count()
    )];
    if items.iter().any(|i| i.token_budget != budget) {
        lines.push("  NOTE: inconsistent token_budget values; planning against the largest".into());
    }
    let mut by_id: BTreeMap<&str, &ContextRefresh> = BTreeMap::new();
    let mut dropped: Vec<(String, String)> = Vec::new();
    let mut dropped_ids: BTreeSet<&str> = BTreeSet::new();
    for i in items {
        if blank(&i.id) || by_id.insert(i.id.as_str(), i).is_some() {
            dropped.push((i.id.clone(), "blank or duplicate id".into()));
            dropped_ids.insert(i.id.as_str());
        }
    }
    // Fresh items need no refresh and already satisfy dependents.
    let mut satisfied: BTreeSet<&str> = items.iter()
        .filter(|i| !i.stale && by_id.contains_key(i.id.as_str()))
        .map(|i| i.id.as_str()).collect();
    let fresh = satisfied.len();
    let mut remaining: BTreeSet<&str> = items.iter()
        .filter(|i| i.stale && by_id.contains_key(i.id.as_str()) && !dropped_ids.contains(i.id.as_str()))
        .map(|i| i.id.as_str()).collect();
    let mut order: Vec<&ContextRefresh> = Vec::new();
    let mut spent: u64 = 0;
    loop {
        // Cascade: unknown or dropped source dooms the dependent.
        let doomed: Vec<(&str, String)> = remaining.iter().filter_map(|id| {
            by_id[id].depends_on.iter().find_map(|d| {
                if !by_id.contains_key(d.as_str()) {
                    Some((*id, format!("source {d} unknown")))
                } else if dropped_ids.contains(d.as_str()) {
                    Some((*id, format!("source {d} dropped")))
                } else { None }
            })
        }).collect();
        if !doomed.is_empty() {
            for (id, why) in doomed {
                remaining.remove(id);
                dropped_ids.insert(id);
                dropped.push((id.to_string(), why));
            }
            continue;
        }
        let ready: Vec<&ContextRefresh> = remaining.iter()
            .map(|id| by_id[id])
            .filter(|i| i.depends_on.iter().all(|d| satisfied.contains(d.as_str())))
            .collect();
        if ready.is_empty() {
            for id in remaining.iter() {
                dropped.push((id.to_string(), "dependency cycle (never becomes ready)".into()));
            }
            break;
        }
        // Highest value per token first; zero-cost items go first.
        let ratio = |i: &ContextRefresh| if i.refresh_tokens == 0 { f64::INFINITY }
            else { i.value as f64 / i.refresh_tokens as f64 };
        let pick = ready.iter().max_by(|a, b| {
            ratio(a).total_cmp(&ratio(b)).then(a.value.cmp(&b.value)).then(b.id.cmp(&a.id))
        }).copied().unwrap();
        remaining.remove(pick.id.as_str());
        if pick.value == 0 {
            dropped_ids.insert(pick.id.as_str());
            dropped.push((pick.id.clone(), "zero value (not worth any tokens)".into()));
        } else if spent.saturating_add(pick.refresh_tokens) > budget {
            dropped_ids.insert(pick.id.as_str());
            dropped.push((pick.id.clone(), format!(
                "budget exhausted (needs {} token(s), {} left)",
                pick.refresh_tokens, budget.saturating_sub(spent)
            )));
        } else {
            spent += pick.refresh_tokens;
            satisfied.insert(pick.id.as_str());
            order.push(pick);
        }
        if remaining.is_empty() { break; }
    }
    let mut cumulative = 0u64;
    for (n, i) in order.iter().enumerate() {
        cumulative += i.refresh_tokens;
        lines.push(format!(
            "  {}. refresh {} (value {}, {} token(s), cumulative {cumulative}){}",
            n + 1, i.id, i.value, i.refresh_tokens,
            if i.depends_on.is_empty() { String::new() }
            else { format!(" after {}", i.depends_on.join(", ")) }
        ));
    }
    for (id, why) in &dropped {
        lines.push(format!("  DROPPED {}: {why}", if blank(id) { "<unnamed>" } else { id }));
    }
    lines.push(format!(
        "verdict: refresh {} item(s) for {spent}/{budget} token(s) ({:.1}% of budget), \
         {fresh} already fresh, {} dropped and still stale — dropped items must be \
         excluded from context, not trusted",
        order.len(), pct(spent, budget), dropped.len()
    ));
    lines
}

// UE-528 [flagship RP-06] Authority decision receipt chain. Every
// allow/deny decision leaves a receipt hash-chained to its predecessor
// (canonical hash: fnv1a of "prev|seq|decision|tool|actor|approval|day",
// 16 hex digits), so deleting, reordering or editing a decision breaks
// the chain detectably. Delegated allows must carry an approval that
// survives delegation: present, scoped to the tool, unexpired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorityReceipt {
    pub seq: u64,
    pub receipt_id: String,
    pub prev_hash: String,
    pub hash: String,
    pub decision: String,  // allow | deny
    pub tool: String,
    pub authority: String, // read | write | execute | delegate | payment
    pub actor: String,
    pub delegated_from: String, // blank = direct, not delegated
    pub approval_id: String,
    pub approval_scope: String, // tool name, "prefix/*", or "*"
    pub approval_expires_day: u64,
    pub day: u64,
}
fn authority_receipt_hash(r: &AuthorityReceipt) -> String {
    format!("{:016x}", fnv1a(&format!(
        "{}|{}|{}|{}|{}|{}|{}",
        r.prev_hash.trim(), r.seq, r.decision.trim().to_ascii_lowercase(),
        r.tool, r.actor, r.approval_id, r.day
    )))
}
fn scope_covers(scope: &str, tool: &str) -> bool {
    let s = scope.trim();
    s == "*" || s == tool
        || s.strip_suffix("/*").is_some_and(|p| tool.starts_with(p)
            && tool.as_bytes().get(p.len()) == Some(&b'/'))
}
pub fn authority_receipt_lines(receipts: &[AuthorityReceipt]) -> Vec<String> {
    if receipts.is_empty() {
        return vec![
            "authority receipts: no decision receipts recorded yet".into(),
            "  chain every allow/deny to the previous receipt hash; gaps, tampering \
             and approvals that fail to survive delegation will be caught here"
                .into(),
        ];
    }
    let mut ordered: Vec<&AuthorityReceipt> = receipts.iter().collect();
    ordered.sort_by(|a, b| a.seq.cmp(&b.seq).then(a.receipt_id.cmp(&b.receipt_id)));
    let mut lines = vec![format!("authority receipts: {} receipt(s) in chain order", ordered.len())];
    let (mut allows, mut denies, mut breaks) = (0usize, 0usize, 0usize);
    let mut seen_ids: BTreeSet<&str> = BTreeSet::new();
    let mut prev: Option<&AuthorityReceipt> = None;
    for r in &ordered {
        let decision = r.decision.trim().to_ascii_lowercase();
        let authority = r.authority.trim().to_ascii_lowercase();
        let mut issues: Vec<String> = Vec::new();
        if blank(&r.receipt_id) || !seen_ids.insert(r.receipt_id.as_str()) {
            issues.push("blank or duplicate receipt id".into());
        }
        match prev {
            None => {
                let p = r.prev_hash.trim();
                if !(p.is_empty() || p.eq_ignore_ascii_case("genesis")) {
                    issues.push(format!("genesis receipt prev_hash '{p}' is not genesis (chain head missing?)"));
                }
            }
            Some(p) => {
                if r.seq == p.seq {
                    issues.push(format!("duplicate seq {}", r.seq));
                } else if r.seq != p.seq + 1 {
                    issues.push(format!("GAP: seq jumps {} -> {} ({} receipt(s) missing)",
                        p.seq, r.seq, r.seq.saturating_sub(p.seq + 1)));
                }
                if r.prev_hash.trim() != p.hash.trim() {
                    issues.push("TAMPER: prev_hash does not match previous receipt hash".into());
                }
                if r.day < p.day {
                    issues.push("day goes backwards along the chain".into());
                }
            }
        }
        if r.hash.trim() != authority_receipt_hash(r) {
            issues.push("TAMPER: hash does not recompute from receipt contents".into());
        }
        if !matches!(decision.as_str(), "allow" | "deny") {
            issues.push(format!("unclassified decision '{}'", r.decision));
        }
        if !matches!(authority.as_str(), "read" | "write" | "execute" | "delegate" | "payment") {
            issues.push(format!("unclassified authority '{}'", r.authority));
        }
        if blank(&r.tool) || blank(&r.actor) {
            issues.push("tool or actor missing (decision unattributable)".into());
        }
        if decision == "allow" {
            allows += 1;
            let delegated = !blank(&r.delegated_from);
            let needs_approval = delegated || authority != "read";
            if needs_approval && blank(&r.approval_id) {
                issues.push(if delegated {
                    "approval did not survive delegation (no approval id)".into()
                } else {
                    format!("{authority} allow without approval")
                });
            } else if !blank(&r.approval_id) {
                if !scope_covers(&r.approval_scope, &r.tool) {
                    issues.push(format!(
                        "approval {} scope '{}' does not cover tool {}",
                        r.approval_id, r.approval_scope, r.tool
                    ));
                }
                if r.approval_expires_day == 0 {
                    issues.push(format!("approval {} has no expiry recorded", r.approval_id));
                } else if r.day > r.approval_expires_day {
                    issues.push(format!(
                        "approval {} expired day {} before decision day {}",
                        r.approval_id, r.approval_expires_day, r.day
                    ));
                }
            }
        } else if decision == "deny" {
            denies += 1;
        }
        if issues.is_empty() {
            lines.push(format!(
                "  #{} {} {} {} by {}{} day {}",
                r.seq, decision.to_ascii_uppercase(), authority, r.tool, r.actor,
                if blank(&r.delegated_from) { String::new() }
                else { format!(" (delegated from {}, approval {})", r.delegated_from, r.approval_id) },
                r.day
            ));
        } else {
            breaks += 1;
            lines.push(format!("  BROKEN #{} {}: {}", r.seq,
                if blank(&r.receipt_id) { "<unnamed>" } else { &r.receipt_id },
                issues.join("; ")));
        }
        prev = Some(r);
    }
    lines.push(format!(
        "verdict: {allows} allow(s), {denies} deny(ies), {breaks} broken receipt(s) — {}",
        if breaks == 0 {
            "chain intact; every decision is accounted for and approvals survived delegation"
        } else {
            "chain NOT trustworthy; treat allows after the first break as unapproved until re-issued"
        }
    ));
    lines
}

// UE-529 [MCP] Elicitation request feed. MCP servers may ask the user
// for input mid-tool-call; this feed audits that traffic: pending /
// answered / expired state, response validation, and the hard rule
// that secret fields (passwords, tokens, keys) are refused outright —
// a server eliciting a secret is stopped, never answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElicitationRequest {
    pub request_id: String,
    pub server: String,
    pub field: String,
    pub field_type: String, // string | number | boolean | enum | ...
    pub secret: bool,
    pub required: bool,
    pub state: String, // pending | answered | expired | cancelled
    pub response_present: bool,
    pub response_valid: bool,
    pub validation_error: String,
    pub expires_in_secs: i64, // negative = deadline already passed
}
fn secret_looking(field: &str) -> bool {
    let f = field.to_ascii_lowercase();
    ["password", "passwd", "secret", "token", "api_key", "apikey",
     "credential", "private_key", "seed_phrase", "otp", "pin_code"]
        .iter().any(|k| f.contains(k))
}
pub fn elicitation_request_lines(requests: &[ElicitationRequest]) -> Vec<String> {
    if requests.is_empty() {
        return vec![
            "elicitation: no MCP elicitation requests recorded yet".into(),
            "  server input requests will be audited here; secret fields are \
             refused outright and never answered"
                .into(),
        ];
    }
    let mut lines = vec![format!("elicitation: {} request(s) audited", requests.len())];
    let mut per_server: BTreeMap<&str, [usize; 4]> = BTreeMap::new(); // total,pending,answered,expired
    let (mut refused, mut invalid, mut overdue) = (0usize, 0usize, 0usize);
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in requests {
        let state = r.state.trim().to_ascii_lowercase();
        let counts = per_server.entry(r.server.as_str()).or_default();
        counts[0] += 1;
        match state.as_str() {
            "pending" => counts[1] += 1,
            "answered" => counts[2] += 1,
            "expired" => counts[3] += 1,
            _ => {}
        }
        let mut issues: Vec<String> = Vec::new();
        if blank(&r.request_id) || !seen.insert(r.request_id.as_str()) {
            issues.push("blank or duplicate request id".into());
        }
        if blank(&r.server) || blank(&r.field) {
            issues.push("server or field missing".into());
        }
        let is_secret = r.secret || secret_looking(&r.field);
        if is_secret {
            refused += 1;
            issues.push(if state == "answered" {
                "CRITICAL: secret field was ANSWERED — rotate that secret now".into()
            } else {
                "REFUSED: secret field elicitation is never answered".into()
            });
        }
        match state.as_str() {
            "pending" => {
                if r.response_present {
                    issues.push("pending but a response is attached (state inconsistency)".into());
                }
                if r.expires_in_secs < 0 {
                    overdue += 1;
                    issues.push(format!("overdue by {}s, still marked pending (expire it)",
                        -r.expires_in_secs));
                } else if r.required && r.expires_in_secs <= 60 {
                    issues.push(format!("required answer expires in {}s", r.expires_in_secs));
                }
            }
            "answered" => {
                if !r.response_present {
                    invalid += 1;
                    issues.push("answered with no response recorded".into());
                } else if !r.response_valid || !blank(&r.validation_error) {
                    invalid += 1;
                    issues.push(format!("response failed validation{}",
                        if blank(&r.validation_error) { String::new() }
                        else { format!(": {}", r.validation_error) }));
                }
            }
            "expired" => {
                if r.response_present {
                    issues.push("late response arrived after expiry (discarded, not applied)".into());
                }
                if r.required {
                    issues.push("required elicitation expired unanswered (tool call must fail cleanly)".into());
                }
            }
            "cancelled" => {}
            other => issues.push(format!("unclassified state '{other}'")),
        }
        lines.push(format!(
            "  {} {} field '{}' ({}{}) {}{}",
            if blank(&r.request_id) { "<unnamed>" } else { &r.request_id },
            if blank(&r.server) { "<unknown server>" } else { &r.server },
            r.field, r.field_type,
            if r.required { ", required" } else { ", optional" },
            state.to_ascii_uppercase(),
            if issues.is_empty() { String::new() } else { format!(" — {}", issues.join("; ")) }
        ));
    }
    for (server, c) in &per_server {
        lines.push(format!(
            "  server {}: {} request(s), {} pending, {} answered, {} expired",
            if blank(server) { "<unknown>" } else { server }, c[0], c[1], c[2], c[3]
        ));
    }
    lines.push(format!(
        "verdict: {refused} secret request(s) refused, {invalid} invalid response(s), \
         {overdue} overdue pending — {}",
        if refused > 0 {
            "a server asked for secrets; keep refusing and review that server's authority"
        } else if invalid > 0 || overdue > 0 {
            "feed needs cleanup before answers can be trusted"
        } else {
            "elicitation feed clean"
        }
    ));
    lines
}

// UE-530 [MCP] Tool-result cache invalidation. Cached MCP results are
// keyed by input hash AND server schema version: when a server ships a
// new schema, every entry minted under the old one is stale even if
// the input hash matches. Non-idempotent tools must never be cached at
// all. Reclaimable entries are named with their bytes, not purged
// silently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCacheEntry {
    pub key: String,
    pub server: String,
    pub tool: String,
    pub input_hash: String,
    pub schema_version: u64,
    pub current_schema_version: u64,
    pub hits: u64,
    pub misses: u64,
    pub size_bytes: u64,
    pub age_secs: u64,
    pub ttl_secs: u64,
    pub idempotent: bool,
}
fn cache_bytes(n: u64) -> String {
    if n >= 1_048_576 { format!("{:.1} MiB", n as f64 / 1_048_576.0) }
    else if n >= 1024 { format!("{:.1} KiB", n as f64 / 1024.0) }
    else { format!("{n} B") }
}
pub fn tool_cache_invalidation_lines(entries: &[ToolCacheEntry]) -> Vec<String> {
    if entries.is_empty() {
        return vec![
            "tool cache: no cached MCP tool results yet".into(),
            "  entries keyed by input hash + schema version will be audited here; \
             stale-schema and expired entries will be named for invalidation"
                .into(),
        ];
    }
    // Duplicates: same server/tool/input/schema — keep the hottest.
    let mut groups: BTreeMap<(&str, &str, &str, u64), Vec<usize>> = BTreeMap::new();
    for (idx, e) in entries.iter().enumerate() {
        groups.entry((&e.server, &e.tool, &e.input_hash, e.schema_version))
            .or_default().push(idx);
    }
    let mut duplicate: BTreeSet<usize> = BTreeSet::new();
    for idxs in groups.values() {
        if idxs.len() > 1 {
            let keeper = *idxs.iter().max_by_key(|&&i| entries[i].hits).unwrap();
            duplicate.extend(idxs.iter().copied().filter(|i| *i != keeper));
        }
    }
    let mut lines = vec![format!("tool cache: {} entr(ies) audited", entries.len())];
    let (mut hits, mut misses) = (0u64, 0u64);
    let mut reclaim: Vec<(&ToolCacheEntry, Vec<String>)> = Vec::new();
    let mut cold: Vec<&ToolCacheEntry> = Vec::new();
    let mut per_server: BTreeMap<&str, (usize, usize)> = BTreeMap::new(); // total, invalid
    for (idx, e) in entries.iter().enumerate() {
        hits += e.hits;
        misses += e.misses;
        let mut reasons: Vec<String> = Vec::new();
        if blank(&e.key) || blank(&e.input_hash) {
            reasons.push("unkeyed (blank key or input hash)".into());
        }
        if e.schema_version != e.current_schema_version {
            reasons.push(format!("stale schema v{} (server now v{})",
                e.schema_version, e.current_schema_version));
        }
        if e.ttl_secs > 0 && e.age_secs > e.ttl_secs {
            reasons.push(format!("expired (age {}s > ttl {}s)", e.age_secs, e.ttl_secs));
        }
        if !e.idempotent {
            reasons.push("non-idempotent tool result must never be cached".into());
        }
        if duplicate.contains(&idx) {
            reasons.push("duplicate of a hotter entry with same input+schema".into());
        }
        let counts = per_server.entry(e.server.as_str()).or_default();
        counts.0 += 1;
        if reasons.is_empty() {
            if e.hits == 0 && e.ttl_secs > 0 && e.age_secs * 2 > e.ttl_secs {
                cold.push(e);
            }
        } else {
            counts.1 += 1;
            reclaim.push((e, reasons));
        }
    }
    reclaim.sort_by(|a, b| b.0.size_bytes.cmp(&a.0.size_bytes));
    let reclaim_bytes: u64 = reclaim.iter().map(|(e, _)| e.size_bytes).sum();
    for (e, reasons) in &reclaim {
        lines.push(format!(
            "  INVALIDATE {} {}/{} ({}, {} hit(s)): {}",
            if blank(&e.key) { "<unkeyed>" } else { &e.key },
            e.server, e.tool, cache_bytes(e.size_bytes), e.hits, reasons.join("; ")
        ));
    }
    for e in &cold {
        lines.push(format!(
            "  cold {} {}/{} ({}, 0 hits past half its ttl — reclaim candidate)",
            e.key, e.server, e.tool, cache_bytes(e.size_bytes)
        ));
    }
    for (server, (total, invalid)) in &per_server {
        lines.push(format!("  server {server}: {total} entr(ies), {invalid} to invalidate"));
    }
    lines.push(format!(
        "verdict: hit rate {:.1}% ({hits} hit(s), {misses} miss(es)); {} entr(ies) to \
         invalidate reclaiming {}, {} kept — {}",
        pct(hits, hits + misses), reclaim.len(), cache_bytes(reclaim_bytes),
        entries.len() - reclaim.len(),
        if reclaim.is_empty() {
            "cache is schema-current and within ttl"
        } else {
            "invalidate the named entries before serving another cached result"
        }
    ));
    lines
}

#[cfg(test)]
mod tests_part2 {
    use super::*;

    fn mutant(id: &str, file: &str, outcome: &str) -> MutantResult {
        MutantResult { mutant: id.into(), file: file.into(), outcome: outcome.into() }
    }
    fn run(id: &str, results: Vec<MutantResult>) -> MutationRun {
        MutationRun { run_id: id.into(), patch: "p1".into(),
            changed_files: vec!["src/a.rs".into(), "src/b.rs".into()], results }
    }

    #[test]
    fn mutation_flaky_and_uncovered_named() {
        let lines = mutation_runner_lines(&[
            run("r1", vec![mutant("m1", "src/a.rs", "killed"), mutant("m2", "src/a.rs", "timeout")]),
            run("r2", vec![mutant("m1", "src/a.rs", "survived")]),
        ]);
        let text = lines.join("\n");
        assert!(text.contains("FLAKY") && text.contains("m1"), "{text}");
        assert!(text.contains("INCOMPLETE FEED") && text.contains("src/b.rs"), "{text}");
        assert!(text.contains("50.0% killed (1/2 decisive, 1 timeout"), "{text}");
    }

    #[test]
    fn mutation_empty_and_clean() {
        assert!(mutation_runner_lines(&[])[0].contains("no mutation runs"));
        let lines = mutation_runner_lines(&[run("r1", vec![
            mutant("m1", "src/a.rs", "killed"), mutant("m2", "src/b.rs", "killed"),
        ])]);
        assert!(lines.last().unwrap().contains("every decisive mutant killed"), "{lines:?}");
    }

    fn refresh(id: &str, deps: &[&str], value: u64, cost: u64, budget: u64) -> ContextRefresh {
        ContextRefresh { id: id.into(), depends_on: deps.iter().map(|s| s.to_string()).collect(),
            value, refresh_tokens: cost, stale: true, token_budget: budget }
    }

    #[test]
    fn refresh_orders_by_value_after_sources_and_drops_over_budget() {
        let lines = context_refresh_lines(&[
            refresh("dependent", &["source"], 100, 10, 30),
            refresh("source", &[], 10, 10, 30),
            refresh("pricey", &[], 5, 50, 30),
            refresh("orphan", &["pricey"], 90, 5, 30),
        ]);
        let text = lines.join("\n");
        let src_at = text.find("refresh source").unwrap();
        let dep_at = text.find("refresh dependent").unwrap();
        assert!(src_at < dep_at, "{text}");
        assert!(text.contains("DROPPED pricey: budget exhausted"), "{text}");
        assert!(text.contains("DROPPED orphan: source pricey dropped"), "{text}");
    }

    #[test]
    fn refresh_cycle_and_empty() {
        assert!(context_refresh_lines(&[])[0].contains("no context items"));
        let lines = context_refresh_lines(&[
            refresh("a", &["b"], 10, 1, 100), refresh("b", &["a"], 10, 1, 100),
        ]);
        assert!(lines.join("\n").contains("dependency cycle"), "{lines:?}");
    }

    fn receipt(seq: u64, prev: &str, decision: &str, authority: &str) -> AuthorityReceipt {
        let mut r = AuthorityReceipt {
            seq, receipt_id: format!("rc{seq}"), prev_hash: prev.into(), hash: String::new(),
            decision: decision.into(), tool: "fs/write".into(), authority: authority.into(),
            actor: "agent".into(), delegated_from: String::new(), approval_id: "ap1".into(),
            approval_scope: "fs/*".into(), approval_expires_day: 10, day: 5,
        };
        r.hash = authority_receipt_hash(&r);
        r
    }

    #[test]
    fn receipt_chain_intact_then_tamper_detected() {
        let first = receipt(1, "genesis", "allow", "write");
        let second = receipt(2, &first.hash.clone(), "deny", "execute");
        let ok = authority_receipt_lines(&[first.clone(), second.clone()]);
        assert!(ok.last().unwrap().contains("chain intact"), "{ok:?}");
        let mut tampered = second;
        tampered.decision = "allow".into(); // edit without rehashing
        let bad = authority_receipt_lines(&[first, tampered]);
        let text = bad.join("\n");
        assert!(text.contains("TAMPER: hash does not recompute"), "{text}");
        assert!(text.contains("chain NOT trustworthy"), "{text}");
    }

    #[test]
    fn receipt_gap_and_delegation_approval() {
        assert!(authority_receipt_lines(&[])[0].contains("no decision receipts"));
        let first = receipt(1, "genesis", "allow", "read");
        let mut third = receipt(3, &first.hash.clone(), "allow", "write");
        third.delegated_from = "root".into();
        third.approval_id = String::new();
        third.hash = authority_receipt_hash(&third);
        let text = authority_receipt_lines(&[first, third]).join("\n");
        assert!(text.contains("GAP: seq jumps 1 -> 3"), "{text}");
        assert!(text.contains("approval did not survive delegation"), "{text}");
    }

    fn elicitation(field: &str, state: &str) -> ElicitationRequest {
        ElicitationRequest { request_id: format!("e-{field}"), server: "srv".into(),
            field: field.into(), field_type: "string".into(), secret: false,
            required: true, state: state.into(), response_present: state == "answered",
            response_valid: true, validation_error: String::new(), expires_in_secs: 300 }
    }

    #[test]
    fn elicitation_secret_refused_and_counts() {
        let mut secret = elicitation("api_key", "pending");
        secret.request_id = "e-secret".into();
        let lines = elicitation_request_lines(&[elicitation("name", "answered"), secret]);
        let text = lines.join("\n");
        assert!(text.contains("REFUSED: secret field"), "{text}");
        assert!(text.contains("server srv: 2 request(s), 1 pending, 1 answered"), "{text}");
    }

    #[test]
    fn elicitation_overdue_invalid_and_empty() {
        assert!(elicitation_request_lines(&[])[0].contains("no MCP elicitation"));
        let mut overdue = elicitation("city", "pending");
        overdue.expires_in_secs = -30;
        let mut invalid = elicitation("age", "answered");
        invalid.response_valid = false;
        invalid.validation_error = "not a number".into();
        let text = elicitation_request_lines(&[overdue, invalid]).join("\n");
        assert!(text.contains("overdue by 30s"), "{text}");
        assert!(text.contains("response failed validation: not a number"), "{text}");
    }

    fn cache(key: &str, schema: u64, current: u64) -> ToolCacheEntry {
        ToolCacheEntry { key: key.into(), server: "srv".into(), tool: "search".into(),
            input_hash: format!("h-{key}"), schema_version: schema,
            current_schema_version: current, hits: 9, misses: 1, size_bytes: 2048,
            age_secs: 10, ttl_secs: 3600, idempotent: true }
    }

    #[test]
    fn cache_stale_schema_and_non_idempotent_invalidated() {
        let mut mutating = cache("k3", 2, 2);
        mutating.idempotent = false;
        let lines = tool_cache_invalidation_lines(&[
            cache("k1", 2, 2), cache("k2", 1, 2), mutating,
        ]);
        let text = lines.join("\n");
        assert!(text.contains("INVALIDATE k2") && text.contains("stale schema v1"), "{text}");
        assert!(text.contains("INVALIDATE k3") && text.contains("non-idempotent"), "{text}");
        assert!(text.contains("hit rate 90.0%"), "{text}");
        assert!(text.contains("2 entr(ies) to invalidate reclaiming 4.0 KiB"), "{text}");
    }

    #[test]
    fn cache_duplicate_and_empty() {
        assert!(tool_cache_invalidation_lines(&[])[0].contains("no cached MCP"));
        let mut dup = cache("k2", 1, 1);
        dup.input_hash = "h-k1".into();
        dup.hits = 0;
        let text = tool_cache_invalidation_lines(&[cache("k1", 1, 1), dup]).join("\n");
        assert!(text.contains("INVALIDATE k2") && text.contains("duplicate"), "{text}");
    }
}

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
fn ue531_rank(authority: &str) -> u64 {
    match authority {
        "read" => 1,
        "write" => 2,
        "execute" => 3,
        "delegate" => 4,
        "payment" => 5,
        _ => 0,
    }
}
fn ue531_tool_map(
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
fn ue533_keys(items: &[String]) -> BTreeMap<String, String> {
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
fn ue534_score(authority: u64, evidence: u64, day: u64, newest: u64) -> i64 {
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
    use super::*;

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

// UE-536 [flagship] Counterfactual test selection. AI predicts which
// tests a change can break from changed-symbol coverage; this spine
// checks that prediction deterministically: every changed symbol must
// be covered by a selected test, predicted failures must actually be
// selected (in rank order), risky tests left unselected are named,
// and the selection must fit its budget while still saving real time
// versus the full suite. A selection that saves time by skipping the
// tests most likely to fail is blocked, not celebrated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestSelection {
    pub change: String,
    pub changed_symbols: Vec<String>,
    pub selected_tests: Vec<String>,
    pub covered_symbols: Vec<String>,
    pub predicted_failure_tests: Vec<String>,
    pub unselected_risky_tests: Vec<String>,
    pub flaky_tests: Vec<String>,
    pub budget_tests: u64,
    pub full_suite_tests: u64,
    pub selected_seconds: u64,
    pub full_suite_seconds: u64,
}
pub fn test_selection_lines(selections: &[TestSelection]) -> Vec<String> {
    if selections.is_empty() {
        return vec![
            "test selection: no counterfactual selections recorded yet".into(),
            "  record changed symbols, selected tests and predicted failures; \
             coverage, risky omissions and budget savings will be audited here"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "test selection: {} selection(s) audited",
        selections.len()
    )];
    let (mut ready, mut risky, mut blocked) = (0usize, 0usize, 0usize);
    let mut seen: BTreeMap<u64, String> = BTreeMap::new();
    for s in selections {
        let name = if blank(&s.change) { "<unnamed>" } else { &s.change };
        let selected: BTreeSet<&str> = s.selected_tests.iter().map(String::as_str).collect();
        let covered: BTreeSet<&str> = s.covered_symbols.iter().map(String::as_str).collect();
        let changed: BTreeSet<&str> = s.changed_symbols.iter().map(String::as_str).collect();
        let mut issues: Vec<String> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        if blank(&s.change) {
            issues.push("change id missing".into());
        }
        if changed.is_empty() {
            issues.push("no changed symbols recorded (selection is ungrounded)".into());
        }
        if selected.is_empty() {
            issues.push("no tests selected".into());
        }
        if selected.len() != s.selected_tests.len() {
            warnings.push(format!(
                "{} duplicate selected test(s) deduplicated",
                s.selected_tests.len() - selected.len()
            ));
        }
        let uncovered: Vec<&str> = changed.difference(&covered).copied().collect();
        if !uncovered.is_empty() {
            issues.push(format!(
                "{} changed symbol(s) covered by no selected test: {}",
                uncovered.len(),
                uncovered.join(", ")
            ));
        }
        let phantom: Vec<&str> = covered.difference(&changed).copied().collect();
        if !phantom.is_empty() {
            warnings.push(format!(
                "coverage claimed for {} unchanged symbol(s): {}",
                phantom.len(),
                phantom.join(", ")
            ));
        }
        // Predicted failures are ranked: the top prediction matters most,
        // and any predicted failure left unselected defeats the purpose.
        let mut missed: Vec<String> = Vec::new();
        for (rank, t) in s.predicted_failure_tests.iter().enumerate() {
            if !selected.contains(t.as_str()) {
                missed.push(format!("#{} {t}", rank + 1));
            }
        }
        if !missed.is_empty() {
            issues.push(format!(
                "{} predicted-failure test(s) not selected: {}",
                missed.len(),
                missed.join(", ")
            ));
        }
        let risky_left: Vec<&str> = s
            .unselected_risky_tests
            .iter()
            .map(String::as_str)
            .filter(|t| !selected.contains(t))
            .collect();
        if !risky_left.is_empty() {
            warnings.push(format!(
                "{} risky test(s) left unselected: {}",
                risky_left.len(),
                risky_left.join(", ")
            ));
        }
        let flaky_selected: Vec<&str> = s
            .flaky_tests
            .iter()
            .map(String::as_str)
            .filter(|t| selected.contains(t))
            .collect();
        if !flaky_selected.is_empty() {
            warnings.push(format!(
                "{} selected test(s) known flaky (failure will be ambiguous): {}",
                flaky_selected.len(),
                flaky_selected.join(", ")
            ));
        }
        if s.budget_tests == 0 {
            issues.push("selection budget is zero/unset".into());
        } else if selected.len() as u64 > s.budget_tests {
            issues.push(format!(
                "selection of {} exceeds budget {}",
                selected.len(),
                s.budget_tests
            ));
        }
        if s.full_suite_tests == 0 || s.full_suite_seconds == 0 {
            issues.push("full-suite size/time unknown (savings unverifiable)".into());
        } else if selected.len() as u64 > s.full_suite_tests {
            issues.push("selection larger than the full suite".into());
        }
        if s.selected_seconds > s.full_suite_seconds && s.full_suite_seconds > 0 {
            warnings.push("selected run slower than full suite (no saving)".into());
        }
        let mut fingerprint_src = s.change.clone();
        for t in &selected {
            fingerprint_src.push('|');
            fingerprint_src.push_str(t);
        }
        let fingerprint = fnv1a(&fingerprint_src);
        if let Some(prev) = seen.insert(fingerprint, name.to_string()) {
            warnings.push(format!("identical selection already recorded as {prev}"));
        }
        let coverage = pct(
            changed.intersection(&covered).count() as u64,
            changed.len() as u64,
        );
        let saved_tests = s.full_suite_tests.saturating_sub(selected.len() as u64);
        let saved_secs = s.full_suite_seconds.saturating_sub(s.selected_seconds);
        let verdict = if !issues.is_empty() {
            blocked += 1;
            "BLOCKED"
        } else if !warnings.is_empty() {
            risky += 1;
            "RISKY"
        } else {
            ready += 1;
            "READY"
        };
        lines.push(format!(
            "  {verdict} {name}: {}/{} test(s) selected ({:.1}% of suite, saves {} test(s)/{}s), \
             symbol coverage {:.1}%, {} predicted failure(s) ranked",
            selected.len(),
            s.full_suite_tests,
            pct(selected.len() as u64, s.full_suite_tests),
            saved_tests,
            saved_secs,
            coverage,
            s.predicted_failure_tests.len()
        ));
        for i in &issues {
            lines.push(format!("    BLOCK: {i}"));
        }
        for w in &warnings {
            lines.push(format!("    WARN: {w}"));
        }
    }
    lines.push(format!(
        "verdict: {ready} ready, {risky} risky, {blocked} blocked — blocked selections \
         must widen coverage or select the predicted failures before running"
    ));
    lines
}

// UE-537 AI dependency-migration verification. An AI-planned upgrade is
// only as good as its call-site accounting: every breaking change must
// map to updated call sites, every updated site must be verified, any
// unverified usage blocks the migration by name, and a rollback pin
// naming the old version must exist before the new one lands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyMigration {
    pub dependency: String,
    pub from_version: String,
    pub to_version: String,
    pub breaking_changes: Vec<String>,
    pub call_sites_total: u64,
    pub call_sites_updated: u64,
    pub call_sites_verified: u64,
    pub unverified_usages: Vec<String>,
    pub rollback_pin: String,
    pub tests_passed: u64,
    pub tests_total: u64,
}
pub fn dependency_migration_verification_lines(
    migrations: &[DependencyMigration],
) -> Vec<String> {
    if migrations.is_empty() {
        return vec![
            "dependency migration: no migrations recorded yet".into(),
            "  record breaking changes, call-site updates and a rollback pin; \
             unverified usages will block the migration here"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "dependency migration: {} migration(s) audited",
        migrations.len()
    )];
    let (mut ready, mut blocked) = (0usize, 0usize);
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for m in migrations {
        let name = if blank(&m.dependency) {
            "<unnamed>"
        } else {
            &m.dependency
        };
        let mut issues: Vec<String> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        if blank(&m.dependency) {
            issues.push("dependency name missing".into());
        }
        if blank(&m.from_version) || blank(&m.to_version) {
            issues.push("from/to version missing".into());
        } else if m.from_version.trim() == m.to_version.trim() {
            issues.push(format!("from == to ({}) — not a migration", m.from_version));
        }
        if !seen.insert(format!("{}->{}", m.dependency, m.to_version)) {
            warnings.push("duplicate migration record for this dependency/version".into());
        }
        if m.call_sites_verified > m.call_sites_updated {
            issues.push(format!(
                "verified ({}) exceeds updated ({}) call sites — counts inconsistent",
                m.call_sites_verified, m.call_sites_updated
            ));
        }
        if m.call_sites_updated > m.call_sites_total {
            issues.push(format!(
                "updated ({}) exceeds total ({}) call sites — counts inconsistent",
                m.call_sites_updated, m.call_sites_total
            ));
        }
        if !m.breaking_changes.is_empty() && m.call_sites_total == 0 {
            issues.push(format!(
                "{} breaking change(s) declared but no call sites inventoried",
                m.breaking_changes.len()
            ));
        }
        let not_updated = m.call_sites_total.saturating_sub(m.call_sites_updated);
        if not_updated > 0 && !m.breaking_changes.is_empty() {
            issues.push(format!(
                "{not_updated} call site(s) not updated for {} breaking change(s): {}",
                m.breaking_changes.len(),
                m.breaking_changes.join("; ")
            ));
        } else if not_updated > 0 {
            warnings.push(format!(
                "{not_updated} call site(s) not updated (no breaking changes declared)"
            ));
        }
        let unverified: BTreeSet<&str> =
            m.unverified_usages.iter().map(String::as_str).collect();
        if !unverified.is_empty() {
            issues.push(format!(
                "{} unverified usage(s) block migration: {}",
                unverified.len(),
                unverified.iter().copied().collect::<Vec<_>>().join(", ")
            ));
        }
        let updated_unverified = m
            .call_sites_updated
            .saturating_sub(m.call_sites_verified);
        if updated_unverified > 0 && unverified.is_empty() {
            warnings.push(format!(
                "{updated_unverified} updated call site(s) not yet verified (unnamed)"
            ));
        }
        if blank(&m.rollback_pin) {
            issues.push("no rollback pin recorded".into());
        } else if !blank(&m.from_version) && !m.rollback_pin.contains(m.from_version.trim()) {
            issues.push(format!(
                "rollback pin '{}' does not name from-version {}",
                m.rollback_pin, m.from_version
            ));
        }
        if m.tests_total == 0 {
            warnings.push("no migration tests recorded".into());
        } else if m.tests_passed > m.tests_total {
            issues.push("tests passed exceeds tests total — counts inconsistent".into());
        } else if m.tests_passed < m.tests_total {
            issues.push(format!(
                "{}/{} migration test(s) failing",
                m.tests_total - m.tests_passed,
                m.tests_total
            ));
        }
        let verdict = if issues.is_empty() {
            ready += 1;
            "READY"
        } else {
            blocked += 1;
            "BLOCKED"
        };
        lines.push(format!(
            "  {verdict} {name} {} -> {}: {} breaking change(s), call sites \
             {}/{} updated, {}/{} verified ({:.1}%), tests {}/{}, rollback pin '{}'",
            m.from_version,
            m.to_version,
            m.breaking_changes.len(),
            m.call_sites_updated,
            m.call_sites_total,
            m.call_sites_verified,
            m.call_sites_total,
            pct(m.call_sites_verified, m.call_sites_total),
            m.tests_passed,
            m.tests_total,
            if blank(&m.rollback_pin) {
                "<none>"
            } else {
                &m.rollback_pin
            }
        ));
        for i in &issues {
            lines.push(format!("    BLOCK: {i}"));
        }
        for w in &warnings {
            lines.push(format!("    WARN: {w}"));
        }
    }
    lines.push(format!(
        "verdict: {ready} ready, {blocked} blocked — blocked migrations keep the \
         rollback pin and do not land until every usage is verified"
    ));
    lines
}

// UE-538 Provider failover audit. Standing rule: try ALL providers
// before surfacing an error. This spine audits each request's failover
// chain in order — causes (429/timeout/other), what the retries cost in
// money and latency against budget, and, hardest, any request that
// errored while a configured provider was never tried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderFailover {
    pub request: String,
    pub configured_providers: Vec<String>,
    pub attempted_providers: Vec<String>,
    pub failed_providers: Vec<String>,
    pub failure_causes: Vec<String>,
    pub succeeded_provider: String,
    pub cost_cents: u64,
    pub budget_cents: u64,
    pub latency_ms: u64,
    pub latency_budget_ms: u64,
}
pub fn provider_failover_lines(events: &[ProviderFailover]) -> Vec<String> {
    if events.is_empty() {
        return vec![
            "provider failover: no failover events recorded yet".into(),
            "  record each request's attempted chain and causes; erroring \
             before every provider was tried will be flagged here"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "provider failover: {} request(s) audited",
        events.len()
    )];
    let (mut clean, mut violated) = (0usize, 0usize);
    let (mut total_cost, mut total_latency, mut total_failovers) = (0u64, 0u64, 0u64);
    let (mut n_429, mut n_timeout, mut n_other) = (0usize, 0usize, 0usize);
    for e in events {
        let name = if blank(&e.request) { "<unnamed>" } else { &e.request };
        let configured: BTreeSet<&str> =
            e.configured_providers.iter().map(String::as_str).collect();
        let attempted: BTreeSet<&str> =
            e.attempted_providers.iter().map(String::as_str).collect();
        let failed: BTreeSet<&str> = e.failed_providers.iter().map(String::as_str).collect();
        let mut issues: Vec<String> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        if blank(&e.request) {
            issues.push("request id missing".into());
        }
        if configured.is_empty() {
            issues.push("no configured providers recorded (try-all unverifiable)".into());
        }
        if attempted.is_empty() {
            issues.push("no provider attempted".into());
        }
        if attempted.len() != e.attempted_providers.len() {
            warnings.push("same provider attempted more than once in chain".into());
        }
        let unconfigured: Vec<&str> = attempted.difference(&configured).copied().collect();
        if !unconfigured.is_empty() && !configured.is_empty() {
            warnings.push(format!(
                "attempted provider(s) not in configured set: {}",
                unconfigured.join(", ")
            ));
        }
        let failed_not_attempted: Vec<&str> =
            failed.difference(&attempted).copied().collect();
        if !failed_not_attempted.is_empty() {
            issues.push(format!(
                "failed provider(s) never attempted: {}",
                failed_not_attempted.join(", ")
            ));
        }
        if e.failure_causes.len() != e.failed_providers.len() {
            warnings.push(format!(
                "{} failure cause(s) for {} failed provider(s) — causes incomplete",
                e.failure_causes.len(),
                e.failed_providers.len()
            ));
        }
        for cause in &e.failure_causes {
            let c = cause.to_ascii_lowercase();
            if c.contains("429") || c.contains("rate") {
                n_429 += 1;
            } else if c.contains("timeout") || c.contains("timed out") {
                n_timeout += 1;
            } else {
                n_other += 1;
            }
        }
        let never_tried: Vec<&str> = configured.difference(&attempted).copied().collect();
        if blank(&e.succeeded_provider) {
            if !never_tried.is_empty() {
                issues.push(format!(
                    "TRY-ALL VIOLATION: errored with {} configured provider(s) never tried: {}",
                    never_tried.len(),
                    never_tried.join(", ")
                ));
            }
        } else {
            if !attempted.contains(e.succeeded_provider.as_str()) {
                issues.push(format!(
                    "succeeded provider '{}' not in attempted chain",
                    e.succeeded_provider
                ));
            }
            if failed.contains(e.succeeded_provider.as_str()) {
                issues.push(format!(
                    "succeeded provider '{}' also recorded failed",
                    e.succeeded_provider
                ));
            }
            // Success should end the chain: attempts after it are waste.
            if let Some(pos) = e
                .attempted_providers
                .iter()
                .position(|p| p == &e.succeeded_provider)
            {
                if pos + 1 < e.attempted_providers.len() {
                    warnings.push(format!(
                        "{} attempt(s) recorded after success at chain position {}",
                        e.attempted_providers.len() - pos - 1,
                        pos + 1
                    ));
                }
            }
        }
        if e.budget_cents > 0 && e.cost_cents > e.budget_cents {
            warnings.push(format!(
                "cost {} exceeds budget {}",
                money(e.cost_cents),
                money(e.budget_cents)
            ));
        }
        if e.latency_budget_ms > 0 && e.latency_ms > e.latency_budget_ms {
            warnings.push(format!(
                "latency {}ms exceeds budget {}ms",
                e.latency_ms, e.latency_budget_ms
            ));
        }
        let failovers = e.attempted_providers.len().saturating_sub(1) as u64;
        total_failovers += failovers;
        total_cost += e.cost_cents;
        total_latency += e.latency_ms;
        let verdict = if issues.is_empty() {
            clean += 1;
            "CLEAN"
        } else {
            violated += 1;
            "VIOLATION"
        };
        lines.push(format!(
            "  {verdict} {name}: chain {} -> {}, {failovers} failover(s), cost {}, \
             latency {}ms",
            if e.attempted_providers.is_empty() {
                "<none>".to_string()
            } else {
                e.attempted_providers.join(" -> ")
            },
            if blank(&e.succeeded_provider) {
                "ERROR".to_string()
            } else {
                format!("ok via {}", e.succeeded_provider)
            },
            money(e.cost_cents),
            e.latency_ms
        ));
        for i in &issues {
            lines.push(format!("    BLOCK: {i}"));
        }
        for w in &warnings {
            lines.push(format!("    WARN: {w}"));
        }
    }
    lines.push(format!(
        "totals: {total_failovers} failover(s), cost {}, latency {}ms; causes: \
         {n_429} rate-limit/429, {n_timeout} timeout, {n_other} other",
        money(total_cost),
        total_latency
    ));
    lines.push(format!(
        "verdict: {clean} clean, {violated} violation(s) — every provider is tried \
         before any error reaches Michael"
    ));
    lines
}

// UE-539 [standing mandate] Build-warning feed ingestion. The jobs
// runner emits warnings per crate/file; this spine ingests the feed,
// separates new warnings from known ones, routes dead-code warnings to
// the wiring audit by name, and refuses to trust a stale feed. A clean
// build claim resting on an old feed is labelled as such.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarningFeed {
    pub job: String,
    pub crate_name: String,
    pub file: String,
    pub warnings: Vec<String>,
    pub known_warnings: Vec<String>,
    pub dead_code_warnings: Vec<String>,
    pub age_minutes: u64,
    pub freshness_budget_minutes: u64,
}
pub fn warning_feed_lines(feeds: &[WarningFeed]) -> Vec<String> {
    if feeds.is_empty() {
        return vec![
            "warning feed: no build-warning feeds ingested yet".into(),
            "  ingest the jobs runner's warnings per crate/file; new vs known \
             and dead-code routing will be reported here"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "warning feed: {} feed(s) ingested",
        feeds.len()
    )];
    let (mut fresh, mut stale) = (0usize, 0usize);
    let (mut total, mut total_new, mut total_dead) = (0usize, 0usize, 0usize);
    let mut by_crate: BTreeMap<&str, usize> = BTreeMap::new();
    let mut by_file: BTreeMap<&str, usize> = BTreeMap::new();
    let mut dead_routed: Vec<String> = Vec::new();
    for f in feeds {
        let job = if blank(&f.job) { "<unnamed job>" } else { &f.job };
        let warnings: BTreeSet<&str> = f.warnings.iter().map(String::as_str).collect();
        let known: BTreeSet<&str> = f.known_warnings.iter().map(String::as_str).collect();
        let dead: BTreeSet<&str> =
            f.dead_code_warnings.iter().map(String::as_str).collect();
        let new: Vec<&str> = warnings.difference(&known).copied().collect();
        let vanished: Vec<&str> = known.difference(&warnings).copied().collect();
        let mut issues: Vec<String> = Vec::new();
        if blank(&f.crate_name) {
            issues.push("crate name missing (warnings unattributable)".into());
        }
        if blank(&f.file) {
            issues.push("file missing (warnings unlocatable)".into());
        }
        let dead_not_present: Vec<&str> = dead.difference(&warnings).copied().collect();
        if !dead_not_present.is_empty() {
            issues.push(format!(
                "{} dead-code warning(s) not in feed: {}",
                dead_not_present.len(),
                dead_not_present.join("; ")
            ));
        }
        if f.freshness_budget_minutes == 0 {
            issues.push("freshness budget unset (feed age unverifiable)".into());
            stale += 1;
        } else if f.age_minutes > f.freshness_budget_minutes {
            issues.push(format!(
                "STALE feed: {}min old, budget {}min — do not claim warning state from it",
                f.age_minutes, f.freshness_budget_minutes
            ));
            stale += 1;
        } else {
            fresh += 1;
        }
        total += warnings.len();
        total_new += new.len();
        total_dead += dead.len();
        *by_crate.entry(f.crate_name.as_str()).or_insert(0) += warnings.len();
        *by_file.entry(f.file.as_str()).or_insert(0) += warnings.len();
        for d in &dead {
            dead_routed.push(format!("{}:{} {d}", f.crate_name, f.file));
        }
        lines.push(format!(
            "  {} {job} {}:{} — {} warning(s), {} new, {} known, {} dead-code, \
             feed {}min old{}",
            if issues.is_empty() { "FEED" } else { "ATTENTION" },
            if blank(&f.crate_name) { "?" } else { &f.crate_name },
            if blank(&f.file) { "?" } else { &f.file },
            warnings.len(),
            new.len(),
            warnings.intersection(&known).count(),
            dead.len(),
            f.age_minutes,
            if warnings.len() != f.warnings.len() {
                format!(
                    " ({} duplicate(s) deduplicated)",
                    f.warnings.len() - warnings.len()
                )
            } else {
                String::new()
            }
        ));
        for n in &new {
            lines.push(format!("    NEW: {n}"));
        }
        if !vanished.is_empty() {
            lines.push(format!(
                "    RESOLVED: {} known warning(s) gone: {}",
                vanished.len(),
                vanished.join("; ")
            ));
        }
        for i in &issues {
            lines.push(format!("    BLOCK: {i}"));
        }
    }
    let mut crates: Vec<(&str, usize)> = by_crate.into_iter().collect();
    crates.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let mut files: Vec<(&str, usize)> = by_file.into_iter().collect();
    files.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    if let Some((c, n)) = crates.first() {
        lines.push(format!(
            "  heaviest crate: {c} with {n} warning(s) ({:.1}% of {total})",
            pct(*n as u64, total as u64)
        ));
    }
    if let Some((file, n)) = files.first() {
        lines.push(format!("  heaviest file: {file} with {n} warning(s)"));
    }
    if !dead_routed.is_empty() {
        lines.push(format!(
            "  routed to wiring audit ({} dead-code): {}",
            dead_routed.len(),
            dead_routed.join("; ")
        ));
    }
    lines.push(format!(
        "verdict: {total} warning(s) total, {total_new} new, {total_dead} dead-code \
         routed; {fresh} fresh feed(s), {stale} stale/unverifiable"
    ));
    lines
}

// UE-540 [standing mandate] Settings legacy-key feed. Config load
// reports every key it no longer understands; this spine classifies
// unknown/renamed/removed keys, checks each was migrated or explicitly
// preserved (never silently dropped), and flags no-op legacy keys for
// deletion so settings stay streamlined and every key does real work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacySetting {
    pub key: String,
    pub status: String,
    pub replacement_key: String,
    pub migration_applied: bool,
    pub value_preserved: bool,
    pub is_noop: bool,
    pub source_file: String,
    pub seen_count: u64,
}
pub fn legacy_key_lines(settings: &[LegacySetting]) -> Vec<String> {
    if settings.is_empty() {
        return vec![
            "legacy keys: no legacy settings reported by config load".into(),
            "  unknown, renamed and removed keys will be classified here; \
             nothing is silently dropped or kept as a no-op"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "legacy keys: {} legacy key(s) reported",
        settings.len()
    )];
    let (mut migrated, mut preserved, mut delete, mut attention) = (0, 0, 0, 0);
    let (mut n_unknown, mut n_renamed, mut n_removed, mut n_other) = (0, 0, 0, 0);
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for s in settings {
        *seen.entry(s.key.as_str()).or_insert(0) += 1;
    }
    let mut ordered: Vec<&LegacySetting> = settings.iter().collect();
    ordered.sort_by(|a, b| {
        b.is_noop
            .cmp(&a.is_noop)
            .then(b.seen_count.cmp(&a.seen_count))
            .then(a.key.cmp(&b.key))
    });
    for s in ordered {
        let key = if blank(&s.key) { "<unnamed>" } else { &s.key };
        let status = s.status.trim().to_ascii_lowercase();
        let mut issues: Vec<String> = Vec::new();
        match status.as_str() {
            "unknown" => n_unknown += 1,
            "renamed" => n_renamed += 1,
            "removed" => n_removed += 1,
            _ => {
                n_other += 1;
                issues.push(format!("unclassified status '{}'", s.status));
            }
        }
        if blank(&s.key) {
            issues.push("key name missing".into());
        }
        if seen.get(s.key.as_str()).copied().unwrap_or(0) > 1 {
            issues.push("duplicate legacy-key record".into());
        }
        if blank(&s.source_file) {
            issues.push("source file missing (cannot locate key to fix it)".into());
        }
        if status == "renamed" {
            if blank(&s.replacement_key) {
                issues.push("renamed key has no replacement named".into());
            } else if s.replacement_key.trim() == s.key.trim() {
                issues.push("replacement key equals legacy key".into());
            }
            if !s.migration_applied && !s.value_preserved {
                issues.push(
                    "renamed value neither migrated nor preserved (silent loss)".into(),
                );
            }
        }
        if status == "removed" && s.migration_applied {
            issues.push("removed key claims migration applied — contradictory".into());
        }
        if status == "unknown" && s.migration_applied && blank(&s.replacement_key) {
            issues.push("unknown key migrated to nowhere (no replacement)".into());
        }
        if !s.migration_applied && !s.value_preserved && !s.is_noop {
            issues.push("value neither migrated nor preserved (silent drop)".into());
        }
        let verdict = if !issues.is_empty() {
            attention += 1;
            "ATTENTION"
        } else if s.is_noop {
            delete += 1;
            "DELETE (no-op legacy key)"
        } else if s.migration_applied {
            migrated += 1;
            "MIGRATED"
        } else {
            preserved += 1;
            "PRESERVED"
        };
        lines.push(format!(
            "  {verdict} {key} [{status}]{} in {} (seen {}x): migration {}, \
             preserved {}, no-op {}",
            if blank(&s.replacement_key) {
                String::new()
            } else {
                format!(" -> {}", s.replacement_key)
            },
            if blank(&s.source_file) {
                "?"
            } else {
                &s.source_file
            },
            s.seen_count,
            if s.migration_applied { "applied" } else { "not applied" },
            if s.value_preserved { "yes" } else { "no" },
            if s.is_noop { "yes" } else { "no" }
        ));
        for i in &issues {
            lines.push(format!("    BLOCK: {i}"));
        }
    }
    lines.push(format!(
        "classification: {n_unknown} unknown, {n_renamed} renamed, {n_removed} removed, \
         {n_other} unclassified"
    ));
    lines.push(format!(
        "verdict: {migrated} migrated, {preserved} preserved, {delete} flagged for \
         deletion, {attention} needing attention — old configs parse, no key is a no-op"
    ));
    lines
}

#[cfg(test)]
mod tests_part4 {
    use super::*;

    fn selection() -> TestSelection {
        TestSelection {
            change: "chg-1".into(),
            changed_symbols: vec!["parse".into(), "render".into()],
            selected_tests: vec!["t_parse".into(), "t_render".into()],
            covered_symbols: vec!["parse".into(), "render".into()],
            predicted_failure_tests: vec!["t_parse".into()],
            unselected_risky_tests: vec![],
            flaky_tests: vec![],
            budget_tests: 10,
            full_suite_tests: 100,
            selected_seconds: 30,
            full_suite_seconds: 600,
        }
    }

    #[test]
    fn test_selection_ready_and_empty() {
        assert!(test_selection_lines(&[])[0].contains("no counterfactual"));
        let lines = test_selection_lines(&[selection()]);
        assert!(lines.iter().any(|l| l.contains("READY chg-1")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("1 ready")));
    }

    #[test]
    fn test_selection_blocks_uncovered_and_missed_prediction() {
        let mut s = selection();
        s.covered_symbols = vec!["parse".into()];
        s.predicted_failure_tests = vec!["t_missing".into()];
        s.unselected_risky_tests = vec!["t_risky".into()];
        let lines = test_selection_lines(&[s]);
        assert!(lines.iter().any(|l| l.contains("BLOCKED")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("render")));
        assert!(lines.iter().any(|l| l.contains("#1 t_missing")));
        assert!(lines.iter().any(|l| l.contains("t_risky")));
    }

    fn migration() -> DependencyMigration {
        DependencyMigration {
            dependency: "serde".into(),
            from_version: "1.0.0".into(),
            to_version: "2.0.0".into(),
            breaking_changes: vec!["derive renamed".into()],
            call_sites_total: 4,
            call_sites_updated: 4,
            call_sites_verified: 4,
            unverified_usages: vec![],
            rollback_pin: "serde = \"=1.0.0\"".into(),
            tests_passed: 3,
            tests_total: 3,
        }
    }

    #[test]
    fn dependency_migration_ready() {
        let lines = dependency_migration_verification_lines(&[migration()]);
        assert!(lines.iter().any(|l| l.contains("READY serde")), "{lines:?}");
        assert!(dependency_migration_verification_lines(&[])[0].contains("no migrations"));
    }

    #[test]
    fn dependency_migration_blocks_unverified_and_bad_pin() {
        let mut m = migration();
        m.unverified_usages = vec!["src/a.rs:10".into()];
        m.rollback_pin = "serde = \"2.0.0\"".into();
        m.call_sites_verified = 3;
        let lines = dependency_migration_verification_lines(&[m]);
        assert!(lines.iter().any(|l| l.contains("BLOCKED")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("src/a.rs:10")));
        assert!(lines.iter().any(|l| l.contains("rollback pin")));
    }

    fn failover() -> ProviderFailover {
        ProviderFailover {
            request: "req-1".into(),
            configured_providers: vec!["a".into(), "b".into(), "c".into()],
            attempted_providers: vec!["a".into(), "b".into()],
            failed_providers: vec!["a".into()],
            failure_causes: vec!["429 rate limited".into()],
            succeeded_provider: "b".into(),
            cost_cents: 12,
            budget_cents: 100,
            latency_ms: 900,
            latency_budget_ms: 5000,
        }
    }

    #[test]
    fn provider_failover_clean_chain() {
        let lines = provider_failover_lines(&[failover()]);
        assert!(lines.iter().any(|l| l.contains("CLEAN req-1")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("1 rate-limit/429")));
        assert!(provider_failover_lines(&[])[0].contains("no failover"));
    }

    #[test]
    fn provider_failover_flags_never_tried() {
        let mut e = failover();
        e.succeeded_provider = String::new();
        e.failed_providers = vec!["a".into(), "b".into()];
        e.failure_causes = vec!["429".into(), "timeout".into()];
        let lines = provider_failover_lines(&[e]);
        assert!(lines.iter().any(|l| l.contains("TRY-ALL VIOLATION")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("never tried: c")));
    }

    fn feed() -> WarningFeed {
        WarningFeed {
            job: "job-7".into(),
            crate_name: "termed".into(),
            file: "src/app.rs".into(),
            warnings: vec!["unused fn foo".into(), "unused var x".into()],
            known_warnings: vec!["unused var x".into()],
            dead_code_warnings: vec!["unused fn foo".into()],
            age_minutes: 5,
            freshness_budget_minutes: 60,
        }
    }

    #[test]
    fn warning_feed_new_and_dead_routed() {
        let lines = warning_feed_lines(&[feed()]);
        assert!(lines.iter().any(|l| l.contains("NEW: unused fn foo")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("routed to wiring audit")));
        assert!(warning_feed_lines(&[])[0].contains("no build-warning"));
    }

    #[test]
    fn warning_feed_stale_flagged() {
        let mut f = feed();
        f.age_minutes = 500;
        let lines = warning_feed_lines(&[f]);
        assert!(lines.iter().any(|l| l.contains("STALE feed")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("1 stale")));
    }

    fn legacy() -> LegacySetting {
        LegacySetting {
            key: "old_theme".into(),
            status: "renamed".into(),
            replacement_key: "theme".into(),
            migration_applied: true,
            value_preserved: true,
            is_noop: false,
            source_file: "config.toml".into(),
            seen_count: 2,
        }
    }

    #[test]
    fn legacy_key_migrated_and_noop_deleted() {
        let mut noop = legacy();
        noop.key = "ludicrous".into();
        noop.status = "removed".into();
        noop.replacement_key = String::new();
        noop.migration_applied = false;
        noop.is_noop = true;
        let lines = legacy_key_lines(&[legacy(), noop]);
        assert!(lines.iter().any(|l| l.contains("MIGRATED old_theme")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("DELETE (no-op")));
        assert!(legacy_key_lines(&[])[0].contains("no legacy"));
    }

    #[test]
    fn legacy_key_blocks_silent_loss() {
        let mut s = legacy();
        s.replacement_key = String::new();
        s.migration_applied = false;
        s.value_preserved = false;
        let lines = legacy_key_lines(&[s]);
        assert!(lines.iter().any(|l| l.contains("ATTENTION")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("silent loss")));
    }
}
