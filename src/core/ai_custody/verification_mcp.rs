//! UE-526..UE-530: mutation feed, context refresh, authority receipts, MCP elicitation and tool cache.
#[allow(unused_imports)]
use super::*;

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
pub(super) fn authority_receipt_hash(r: &AuthorityReceipt) -> String {
    format!("{:016x}", fnv1a(&format!(
        "{}|{}|{}|{}|{}|{}|{}",
        r.prev_hash.trim(), r.seq, r.decision.trim().to_ascii_lowercase(),
        r.tool, r.actor, r.approval_id, r.day
    )))
}
pub(super) fn scope_covers(scope: &str, tool: &str) -> bool {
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
pub(super) fn secret_looking(field: &str) -> bool {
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
pub(super) fn cache_bytes(n: u64) -> String {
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
    use super::super::*;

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
