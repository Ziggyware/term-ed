//! UE-521..UE-525: turn-outcome, architecture, doc-claim, approval-capture, and caller extraction feeds.
#[allow(unused_imports)]
use super::*;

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
    use super::super::*;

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
