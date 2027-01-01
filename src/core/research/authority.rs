//! RP-06 MCP Authority Lattice and tool-authority classification.
#[allow(unused_imports)]
use super::*;

// ---------- RP-06: MCP Authority Lattice ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Authority {
    Read,
    Draft,
    Write,
    Execute,
    Delegate,
    Payment,
}

#[derive(Clone, Debug)]
pub struct ToolAuthority {
    pub server: String,
    pub tool: String,
    pub authority: Authority,
    /// Deterministic policy approval required regardless of model ask.
    pub requires_policy_approval: bool,
}

/// Least-authority gate enforced outside the model. Retrieved text is
/// data, never instruction; approval is scoped to one action.
#[derive(Default)]
pub struct AuthorityLattice {
    pub(super) tools: HashMap<String, ToolAuthority>,
    pub decision_log: Vec<String>,
}

impl AuthorityLattice {
    pub fn register(&mut self, entry: ToolAuthority) {
        self.tools
            .insert(format!("{}__{}", entry.server, entry.tool), entry);
    }

    /// May this tool run under a grant ceiling? Unknown tools default
    /// to Execute-level scrutiny: deny unless ceiling covers it and
    /// policy approval is present.
    pub fn authorize(
        &mut self,
        namespaced_tool: &str,
        ceiling: Authority,
        policy_approved: bool,
    ) -> Result<(), String> {
        let (authority, needs_policy) = match self.tools.get(namespaced_tool) {
            Some(entry) => (entry.authority, entry.requires_policy_approval),
            None => (Authority::Execute, true),
        };
        let verdict = if authority > ceiling {
            Err(format!(
                "{namespaced_tool}: needs {authority:?}, grant ceiling is {ceiling:?}"
            ))
        } else if needs_policy && !policy_approved {
            Err(format!(
                "{namespaced_tool}: deterministic policy approval required"
            ))
        } else {
            Ok(())
        };
        self.decision_log.push(format!(
            "{namespaced_tool} authority={authority:?} ceiling={ceiling:?} policy={policy_approved} -> {}",
            if verdict.is_ok() { "allow" } else { "deny" }
        ));
        verdict
    }
}


// ---------- App-layer helpers: classification + rendering ----------

impl Authority {
    pub fn label(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Draft => "draft",
            Self::Write => "write",
            Self::Execute => "execute",
            Self::Delegate => "delegate",
            Self::Payment => "payment",
        }
    }
}


/// Token-boundary verb match: `token` equals `needle` or `needle` plus
/// a plain inflection suffix (`charges`, `deleting`, `creating`,
/// `payments`, `execution`). Substring containment never counts, so
/// `credit` does not match `edit`, `payload` does not match `pay`,
/// and `settings` does not match `set`.
pub(super) fn authority_token_matches(token: &str, needle: &str) -> bool {
    const SUFFIXES: &[&str] = &[
        "s", "es", "d", "ed", "ing", "er", "ers", "ment", "ments", "ion", "ions", "able",
    ];
    if token == needle {
        return true;
    }
    if let Some(rest) = token.strip_prefix(needle)
        && SUFFIXES.contains(&rest)
    {
        return true;
    }
    // Drop-final-e stems: creating, charging, executing,
    // delegation, executable.
    if let Some(stem) = needle.strip_suffix('e')
        && let Some(rest) = token.strip_prefix(stem)
        && matches!(rest, "ing" | "ion" | "able" | "ed")
    {
        return true;
    }
    false
}

pub(super) fn authority_hit(tokens: &[String], needles: &[&str]) -> bool {
    tokens
        .iter()
        .any(|token| needles.iter().any(|n| authority_token_matches(token, n)))
}

/// Non-escalating classes (execute/write/draft/read) from one token
/// set. A draft/compose verb wins over generic create/update — making
/// a draft commits nothing — unless a committing verb (send, delete,
/// publish, ...) is also present, which is a real write.
pub(super) fn classify_routine(tokens: &[String]) -> Option<Authority> {
    let draft = authority_hit(tokens, &["draft", "compose", "preview", "propose"]);
    let committing = authority_hit(
        tokens,
        &[
            "send", "delete", "publish", "post", "upload", "commit", "push", "merge",
        ],
    );
    if draft && !committing {
        return Some(Authority::Draft);
    }
    if authority_hit(
        tokens,
        &[
            "execute", "exec", "run", "shell", "command", "eval", "script", "deploy", "install",
            "restart", "kill",
        ],
    ) {
        return Some(Authority::Execute);
    }
    if authority_hit(
        tokens,
        &[
            "delete", "write", "edit", "create", "update", "send", "remove", "post", "publish",
            "upload", "move", "rename", "insert", "patch", "commit", "push", "merge", "set", "add",
            "close", "approve", "modify", "save", "apply",
        ],
    ) {
        return Some(Authority::Write);
    }
    if draft {
        return Some(Authority::Draft);
    }
    if authority_hit(
        tokens,
        &[
            "get", "list", "read", "search", "fetch", "view", "show", "find", "query", "describe",
            "inspect", "lookup", "check", "status", "count",
        ],
    ) {
        return Some(Authority::Read);
    }
    None
}

/// Deterministic least-authority classification of one MCP tool from
/// its name + description (the server name only fills the returned
/// entry; it never classifies, so every tool on a payments server is
/// not automatically a payment tool).
///
/// Precedence, highest scrutiny first:
/// 1. Payment / Delegate keywords anywhere in name or description —
///    a server cannot talk its way out of scrutiny, so
///    `get_payment_status` and `read_agent_logs` still escalate.
/// 2. The tool name's routine verb (execute/write/draft/read) — the
///    name is the verb the server chose, so `read_file` described as
///    "read a file for editing" stays Read.
/// 3. The description's routine verb, when the name carries none
///    (`filesystem`: "write files to disk" is Write).
/// 4. Unknown: Execute with policy approval, matching the lattice's
///    unknown-tool scrutiny.
///
/// `requires_policy_approval` is set for Execute, Delegate, and
/// Payment (the classes that always need a deterministic gate outside
/// the model); Read/Draft/Write run under the normal per-call
/// permission flow.
pub fn classify_tool_authority(server: &str, tool: &str, description: &str) -> ToolAuthority {
    let name_tokens = search_tokens(tool);
    let description_tokens = search_tokens(description);
    let everywhere: Vec<String> = name_tokens
        .iter()
        .chain(description_tokens.iter())
        .cloned()
        .collect();
    let authority = if authority_hit(
        &everywhere,
        &[
            "payment", "pay", "charge", "purchase", "refund", "checkout", "payout", "billing",
            "withdraw",
        ],
    ) {
        Authority::Payment
    } else if authority_hit(&everywhere, &["delegate", "spawn", "agent", "subagent"]) {
        Authority::Delegate
    } else if let Some(level) = classify_routine(&name_tokens) {
        level
    } else if let Some(level) = classify_routine(&description_tokens) {
        level
    } else {
        Authority::Execute
    };
    ToolAuthority {
        server: server.to_string(),
        tool: tool.to_string(),
        authority,
        requires_policy_approval: matches!(
            authority,
            Authority::Execute | Authority::Delegate | Authority::Payment
        ),
    }
}

impl AuthorityLattice {
    /// Classify one tool from its name + description and register the
    /// result, returning the registered entry for display/logging.
    pub fn register_classified(
        &mut self,
        server: &str,
        tool: &str,
        description: &str,
    ) -> ToolAuthority {
        let entry = classify_tool_authority(server, tool, description);
        self.register(entry.clone());
        entry
    }

    pub fn registered_count(&self) -> usize {
        self.tools.len()
    }

    /// Deterministic rendering for both surfaces: header, then one
    /// sorted line per registered tool (HashMap order never leaks).
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "authority lattice: {} tools registered · {} decisions logged",
            self.tools.len(),
            self.decision_log.len()
        )];
        if self.tools.is_empty() {
            lines.push("  (no tools registered)".to_string());
            return lines;
        }
        let mut entries: Vec<&ToolAuthority> = self.tools.values().collect();
        entries.sort_by(|a, b| a.server.cmp(&b.server).then_with(|| a.tool.cmp(&b.tool)));
        for entry in entries {
            lines.push(format!(
                "  {}__{}: {}{}",
                entry.server,
                entry.tool,
                entry.authority.label(),
                if entry.requires_policy_approval {
                    " (policy approval required)"
                } else {
                    ""
                }
            ));
        }
        lines
    }
}


#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn authority_lattice_enforces_ceiling_and_policy() {
        let mut lattice = AuthorityLattice::default();
        lattice.register(ToolAuthority {
            server: "fs".into(),
            tool: "read".into(),
            authority: Authority::Read,
            requires_policy_approval: false,
        });
        lattice.register(ToolAuthority {
            server: "pay".into(),
            tool: "charge".into(),
            authority: Authority::Payment,
            requires_policy_approval: true,
        });
        assert!(
            lattice
                .authorize("fs__read", Authority::Read, false)
                .is_ok()
        );
        assert!(
            lattice
                .authorize("pay__charge", Authority::Write, true)
                .is_err()
        );
        assert!(
            lattice
                .authorize("pay__charge", Authority::Payment, false)
                .is_err()
        );
        assert!(
            lattice
                .authorize("pay__charge", Authority::Payment, true)
                .is_ok()
        );
        // Unknown tool: default scrutiny.
        assert!(
            lattice
                .authorize("mystery__tool", Authority::Read, true)
                .is_err()
        );
        assert_eq!(lattice.decision_log.len(), 5);
    }

    #[test]
    fn classify_tool_authority_levels_and_policy() {
        let level = |tool: &str, desc: &str| classify_tool_authority("srv", tool, desc);
        // Payment: name or description, always policy-gated.
        let charge = level("charge_card", "Charge a credit card");
        assert_eq!(charge.authority, Authority::Payment);
        assert!(charge.requires_policy_approval);
        assert_eq!(charge.server, "srv");
        assert_eq!(charge.tool, "charge_card");
        assert_eq!(level("create_payment", "").authority, Authority::Payment);
        assert_eq!(
            level("buy", "Purchase the item").authority,
            Authority::Payment
        );
        // Payment keywords escalate even under a read verb.
        assert_eq!(
            level("get_payment_status", "").authority,
            Authority::Payment
        );
        // Delegate.
        let spawn = level("spawn_subagent", "Spawn a worker");
        assert_eq!(spawn.authority, Authority::Delegate);
        assert!(spawn.requires_policy_approval);
        assert_eq!(level("delegate_task", "").authority, Authority::Delegate);
        // Execute vs Write.
        let shell = level("run_shell", "Run a shell command");
        assert_eq!(shell.authority, Authority::Execute);
        assert!(shell.requires_policy_approval);
        assert_eq!(level("execute_command", "").authority, Authority::Execute);
        let delete = level("delete_file", "Delete a file");
        assert_eq!(delete.authority, Authority::Write);
        assert!(!delete.requires_policy_approval);
        assert_eq!(level("send_email", "").authority, Authority::Write);
        assert_eq!(level("update_record", "").authority, Authority::Write);
        // Draft/compose commit nothing; sending a draft does.
        assert_eq!(level("compose_message", "").authority, Authority::Draft);
        assert_eq!(
            level("create_draft", "Create a draft").authority,
            Authority::Draft
        );
        assert_eq!(level("send_draft", "").authority, Authority::Write);
        // Read.
        for tool in [
            "get_user",
            "list_files",
            "read_file",
            "search_code",
            "fetch_url",
        ] {
            let entry = level(tool, "");
            assert_eq!(entry.authority, Authority::Read, "{tool}");
            assert!(!entry.requires_policy_approval, "{tool}");
        }
        // Unknown: Execute + policy.
        let unknown = level("frobnicate", "Does a thing");
        assert_eq!(unknown.authority, Authority::Execute);
        assert!(unknown.requires_policy_approval);
    }

    #[test]
    fn classify_tool_authority_word_boundaries_and_case() {
        let level = |tool: &str, desc: &str| classify_tool_authority("srv", tool, desc).authority;
        // Substrings never fire: credit != edit, payload != pay,
        // settings != set.
        assert_eq!(
            level("get_credit_score", "Read credit history"),
            Authority::Read
        );
        assert_eq!(level("get_payload", "Returns the payload"), Authority::Read);
        assert_eq!(level("get_settings", ""), Authority::Read);
        assert_eq!(level("payload", "Returns a payload"), Authority::Execute);
        // Case-insensitive, camelCase split, inflections.
        assert_eq!(level("DELETE_FILE", ""), Authority::Write);
        assert_eq!(level("ChargeCard", ""), Authority::Payment);
        assert_eq!(level("readFile", ""), Authority::Read);
        assert_eq!(level("deleting_files", ""), Authority::Write);
        assert_eq!(level("list_payments", ""), Authority::Payment);
        // The name's verb beats incidental description verbs; the
        // description classifies only when the name carries no verb.
        assert_eq!(
            level("read_file", "Read a file for editing"),
            Authority::Read
        );
        assert_eq!(level("filesystem", "Write files to disk"), Authority::Write);
    }

    #[test]
    fn authority_lattice_register_classified_and_lines() {
        let mut lattice = AuthorityLattice::default();
        assert_eq!(lattice.registered_count(), 0);
        assert!(lattice.lines().iter().any(|l| l.contains("no tools")));
        let entry = lattice.register_classified("fs", "read_file", "Read a file");
        assert_eq!(entry.authority, Authority::Read);
        lattice.register_classified("pay", "charge_card", "Charge a card");
        assert_eq!(lattice.registered_count(), 2);
        let lines = lattice.lines();
        assert!(lines[0].contains("2 tools registered"));
        // Sorted by server, policy marked only where required.
        assert!(lines[1].contains("fs__read_file: read"));
        assert!(!lines[1].contains("policy"));
        assert!(lines[2].contains("pay__charge_card: payment (policy approval required)"));
        // Re-registering the same tool replaces, never duplicates.
        lattice.register_classified("fs", "read_file", "Read a file");
        assert_eq!(lattice.registered_count(), 2);
    }
}
