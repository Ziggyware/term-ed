//! Multi-agent editing transaction ledger (UE-370): every agent edit
//! is a transaction with provenance — which agent proposed it, what
//! files it touches, what verification passed, and who decided —
//! moving through a validated lifecycle instead of landing silently.
//! Concurrent agents editing the same file surface as explicit
//! conflicts ([`Ledger::conflicts`]) for merge review, never as
//! silent overwrites. Shared core: TUI and desktop render the same
//! [`Ledger::lines`]; no rendering or model calls here. Persistence
//! follows the house pattern (`debug.rs`/`macros.rs`, UE-326): atomic
//! save (temp + fsync + rename), corrupt file quarantined to
//! `<path>.corrupt-<unix_secs>`, never silently overwritten.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Hard cap on ledger entries. When full, the oldest terminal
/// (rejected / rolled-back / applied) transaction is evicted to make
/// room; open transactions are never evicted — if all entries are
/// open, [`Ledger::propose`] fails instead of dropping live work.
pub const MAX_TRANSACTIONS: usize = 200;

/// Transaction lifecycle. Valid transitions:
/// `Proposed → Approved → Applied → RolledBack`, and
/// `Proposed|Approved → Rejected`. Everything else is an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TxState {
    Proposed,
    Approved,
    Applied,
    Rejected,
    RolledBack,
}

impl TxState {
    pub const ALL: [TxState; 5] = [
        TxState::Proposed,
        TxState::Approved,
        TxState::Applied,
        TxState::Rejected,
        TxState::RolledBack,
    ];

    pub fn title(self) -> &'static str {
        match self {
            TxState::Proposed => "proposed",
            TxState::Approved => "approved",
            TxState::Applied => "applied",
            TxState::Rejected => "rejected",
            TxState::RolledBack => "rolled back",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            TxState::Proposed => "proposed",
            TxState::Approved => "approved",
            TxState::Applied => "applied",
            TxState::Rejected => "rejected",
            TxState::RolledBack => "rolled_back",
        }
    }

    /// Parse a slug, tolerating case, spaces, and hyphens.
    pub fn from_slug(slug: &str) -> Option<TxState> {
        let normalized = slug.trim().to_ascii_lowercase().replace([' ', '-'], "_");
        TxState::ALL
            .into_iter()
            .find(|state| state.slug() == normalized)
    }

    /// Open = still in flight and able to conflict with other work.
    pub fn is_open(self) -> bool {
        matches!(self, TxState::Proposed | TxState::Approved)
    }

    /// Terminal = no further transitions except `Applied →
    /// RolledBack`; eligible for cap eviction.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            TxState::Applied | TxState::Rejected | TxState::RolledBack
        )
    }
}

/// One agent edit transaction. Timestamps are Unix epoch
/// milliseconds supplied by the caller (this module is clock-free).
/// `verification` names the checks that passed (build, tests,
/// adversarial review, PatchProof, …) in the order recorded.
/// `provenance` is the free-text why/who-approved note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    pub id: String,
    pub agent: String,
    pub summary: String,
    pub files: Vec<String>,
    pub state: TxState,
    #[serde(default)]
    pub verification: Vec<String>,
    pub created_ms: u64,
    #[serde(default)]
    pub decided_ms: Option<u64>,
    #[serde(default)]
    pub provenance: String,
}

impl Transaction {
    /// A new `Proposed` transaction.
    pub fn new(
        id: impl Into<String>,
        agent: impl Into<String>,
        summary: impl Into<String>,
        files: Vec<String>,
        created_ms: u64,
    ) -> Self {
        Transaction {
            id: id.into(),
            agent: agent.into(),
            summary: summary.into(),
            files,
            state: TxState::Proposed,
            verification: Vec::new(),
            created_ms,
            decided_ms: None,
            provenance: String::new(),
        }
    }

    pub fn with_provenance(mut self, provenance: impl Into<String>) -> Self {
        self.provenance = provenance.into();
        self
    }

    pub fn with_verification(mut self, verification: Vec<String>) -> Self {
        self.verification = verification;
        self
    }

    fn summary_line(&self) -> String {
        let mut line = format!(
            "[{}] {} {}: {} — {}",
            self.state.title(),
            self.id,
            self.agent,
            self.summary,
            self.files.join(", ")
        );
        if !self.verification.is_empty() {
            line.push_str(&format!(" (verified: {})", self.verification.join(", ")));
        }
        if !self.provenance.trim().is_empty() {
            line.push_str(&format!(" — {}", self.provenance.trim()));
        }
        line
    }
}

/// One file touched by two or more open transactions: the merge
/// review surface. `transaction_ids` is in ledger order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub file: String,
    pub transaction_ids: Vec<String>,
}

/// On-disk shape: `{"version":1,"transactions":[...]}`. A bare JSON
/// array of transactions is also accepted on load.
#[derive(Serialize, Deserialize)]
struct LedgerFile {
    version: u32,
    transactions: Vec<Transaction>,
}

/// The transaction ledger, in proposal order (oldest first).
/// `last_quarantine` is runtime-only, never serialized.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ledger {
    transactions: Vec<Transaction>,
    last_quarantine: Option<PathBuf>,
}

impl Ledger {
    pub fn new() -> Self {
        Ledger::default()
    }

    pub fn len(&self) -> usize {
        self.transactions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.transactions.is_empty()
    }

    pub fn transactions(&self) -> &[Transaction] {
        &self.transactions
    }

    pub fn get(&self, id: &str) -> Option<&Transaction> {
        self.transactions.iter().find(|tx| tx.id == id)
    }

    pub fn by_state(&self, state: TxState) -> Vec<&Transaction> {
        self.transactions
            .iter()
            .filter(|tx| tx.state == state)
            .collect()
    }

    pub fn count_by_state(&self, state: TxState) -> usize {
        self.transactions
            .iter()
            .filter(|tx| tx.state == state)
            .count()
    }

    /// Open (proposed or approved) transactions, in ledger order.
    pub fn open(&self) -> Vec<&Transaction> {
        self.transactions
            .iter()
            .filter(|tx| tx.state.is_open())
            .collect()
    }

    /// Record a new transaction. It must arrive `Proposed` with a
    /// non-empty unique id, agent, summary, and at least one file
    /// (files are trimmed and deduped). Enforces
    /// [`MAX_TRANSACTIONS`] by evicting the oldest terminal entry;
    /// errors when the ledger is full of open work.
    pub fn propose(&mut self, mut tx: Transaction) -> Result<(), String> {
        tx.id = tx.id.trim().to_string();
        tx.agent = tx.agent.trim().to_string();
        tx.summary = tx.summary.trim().to_string();
        tx.provenance = tx.provenance.trim().to_string();
        tx.files = normalize_list(tx.files);
        tx.verification = normalize_list(tx.verification);
        if tx.id.is_empty() {
            return Err("transaction id must not be empty".to_string());
        }
        if tx.agent.is_empty() {
            return Err(format!("transaction {}: agent must not be empty", tx.id));
        }
        if tx.summary.is_empty() {
            return Err(format!("transaction {}: summary must not be empty", tx.id));
        }
        if tx.files.is_empty() {
            return Err(format!(
                "transaction {}: at least one file is required",
                tx.id
            ));
        }
        if tx.state != TxState::Proposed {
            return Err(format!(
                "transaction {}: new transactions must be proposed, not {}",
                tx.id,
                tx.state.title()
            ));
        }
        if self.get(&tx.id).is_some() {
            return Err(format!("duplicate transaction id: {}", tx.id));
        }
        if self.transactions.len() >= MAX_TRANSACTIONS {
            match self
                .transactions
                .iter()
                .position(|existing| existing.state.is_terminal())
            {
                Some(victim) => {
                    self.transactions.remove(victim);
                }
                None => {
                    return Err(format!(
                        "ledger full ({MAX_TRANSACTIONS} open transactions); \
                         decide or reject some before proposing more"
                    ));
                }
            }
        }
        self.transactions.push(tx);
        Ok(())
    }

    /// `Proposed → Approved`, stamping `decided_ms`.
    pub fn approve(&mut self, id: &str, decided_ms: u64) -> Result<(), String> {
        self.transition(
            id,
            "approve",
            &[TxState::Proposed],
            TxState::Approved,
            Some(decided_ms),
        )
    }

    /// `Proposed|Approved → Rejected`, stamping `decided_ms`.
    pub fn reject(&mut self, id: &str, decided_ms: u64) -> Result<(), String> {
        self.transition(
            id,
            "reject",
            &[TxState::Proposed, TxState::Approved],
            TxState::Rejected,
            Some(decided_ms),
        )
    }

    /// `Approved → Applied`, recording the verification checks that
    /// passed (merged with any already recorded, deduped).
    /// `decided_ms` keeps the approval stamp.
    pub fn mark_applied(&mut self, id: &str, verification: Vec<String>) -> Result<(), String> {
        self.transition(id, "apply", &[TxState::Approved], TxState::Applied, None)?;
        if let Some(tx) = self.transactions.iter_mut().find(|tx| tx.id == id) {
            for check in normalize_list(verification) {
                if !tx.verification.contains(&check) {
                    tx.verification.push(check);
                }
            }
        }
        Ok(())
    }

    /// `Applied → RolledBack`, stamping `decided_ms` with the
    /// rollback time.
    pub fn rollback(&mut self, id: &str, decided_ms: u64) -> Result<(), String> {
        self.transition(
            id,
            "roll back",
            &[TxState::Applied],
            TxState::RolledBack,
            Some(decided_ms),
        )
    }

    /// Record one passed verification check on a transaction that is
    /// proposed, approved, or applied. Duplicates are ignored.
    /// Returns whether the check was newly recorded.
    pub fn add_verification(&mut self, id: &str, check: &str) -> Result<bool, String> {
        let check = check.trim();
        if check.is_empty() {
            return Err("verification check must not be empty".to_string());
        }
        let tx = self
            .transactions
            .iter_mut()
            .find(|tx| tx.id == id)
            .ok_or_else(|| format!("unknown transaction: {id}"))?;
        if !matches!(
            tx.state,
            TxState::Proposed | TxState::Approved | TxState::Applied
        ) {
            return Err(format!(
                "transaction {id}: cannot add verification while {}",
                tx.state.title()
            ));
        }
        if tx.verification.iter().any(|existing| existing == check) {
            return Ok(false);
        }
        tx.verification.push(check.to_string());
        Ok(true)
    }

    fn transition(
        &mut self,
        id: &str,
        action: &str,
        allowed_from: &[TxState],
        next: TxState,
        decided_ms: Option<u64>,
    ) -> Result<(), String> {
        let tx = self
            .transactions
            .iter_mut()
            .find(|tx| tx.id == id)
            .ok_or_else(|| format!("unknown transaction: {id}"))?;
        if !allowed_from.contains(&tx.state) {
            return Err(format!(
                "transaction {id}: cannot {action} from state {}",
                tx.state.title()
            ));
        }
        tx.state = next;
        if let Some(decided_ms) = decided_ms {
            tx.decided_ms = Some(decided_ms);
        }
        Ok(())
    }

    /// Every file touched by two or more open (proposed/approved)
    /// transactions, sorted by file path. Applied/rejected/
    /// rolled-back transactions never conflict.
    pub fn conflicts(&self) -> Vec<Conflict> {
        let mut by_file: Vec<Conflict> = Vec::new();
        for tx in self.transactions.iter().filter(|tx| tx.state.is_open()) {
            for file in &tx.files {
                match by_file.iter_mut().find(|c| &c.file == file) {
                    Some(conflict) => conflict.transaction_ids.push(tx.id.clone()),
                    None => by_file.push(Conflict {
                        file: file.clone(),
                        transaction_ids: vec![tx.id.clone()],
                    }),
                }
            }
        }
        by_file.retain(|conflict| conflict.transaction_ids.len() > 1);
        by_file.sort_by(|a, b| a.file.cmp(&b.file));
        by_file
    }

    /// Conflicts involving one transaction (empty when it is not
    /// open or touches nothing contested).
    pub fn conflicts_for(&self, id: &str) -> Vec<Conflict> {
        self.conflicts()
            .into_iter()
            .filter(|conflict| conflict.transaction_ids.iter().any(|tx_id| tx_id == id))
            .collect()
    }

    /// Rendering shared by TUI and desktop: header counts, one line
    /// per transaction (newest last), then a conflicts section when
    /// any open transactions contest a file.
    pub fn lines(&self) -> Vec<String> {
        let counts: Vec<String> = TxState::ALL
            .into_iter()
            .filter(|state| self.count_by_state(*state) > 0)
            .map(|state| format!("{} {}", self.count_by_state(state), state.title()))
            .collect();
        let mut lines = vec![if counts.is_empty() {
            "Edit transactions (0):".to_string()
        } else {
            format!(
                "Edit transactions ({}: {}):",
                self.transactions.len(),
                counts.join(", ")
            )
        }];
        if self.transactions.is_empty() {
            lines.push("  (no agent edits recorded yet)".to_string());
            return lines;
        }
        lines.extend(self.transactions.iter().map(|tx| tx.summary_line()));
        let conflicts = self.conflicts();
        if !conflicts.is_empty() {
            lines.push(format!("Conflicts ({}):", conflicts.len()));
            for conflict in conflicts {
                lines.push(format!(
                    "  {} contested by {}",
                    conflict.file,
                    conflict.transaction_ids.join(", ")
                ));
            }
        }
        lines
    }

    /// Serialize to the versioned JSON file shape (pretty-printed).
    pub fn serialize(&self) -> String {
        let file = LedgerFile {
            version: 1,
            transactions: self.transactions.clone(),
        };
        // Serializing plain data cannot fail; never panic if it does.
        serde_json::to_string_pretty(&file)
            .unwrap_or_else(|_| "{\"version\":1,\"transactions\":[]}".to_string())
    }

    /// Parse a serialized ledger, re-validating every entry (unique
    /// non-empty id/agent/summary, at least one file) and enforcing
    /// the cap by evicting oldest terminal entries. Corruption is an
    /// error, never a silent partial load.
    pub fn deserialize(text: &str) -> Result<Ledger, String> {
        let parsed: Vec<Transaction> = match serde_json::from_str::<LedgerFile>(text) {
            Ok(file) => {
                if file.version > 1 {
                    return Err(format!(
                        "edit transaction format version {} is newer than supported (1)",
                        file.version
                    ));
                }
                file.transactions
            }
            Err(wrapper_error) => serde_json::from_str::<Vec<Transaction>>(text)
                .map_err(|_| format!("invalid edit transaction data: {wrapper_error}"))?,
        };
        let mut ledger = Ledger::new();
        for (index, mut tx) in parsed.into_iter().enumerate() {
            tx.id = tx.id.trim().to_string();
            tx.agent = tx.agent.trim().to_string();
            tx.summary = tx.summary.trim().to_string();
            tx.provenance = tx.provenance.trim().to_string();
            tx.files = normalize_list(tx.files);
            tx.verification = normalize_list(tx.verification);
            if tx.id.is_empty() || tx.agent.is_empty() || tx.summary.is_empty() {
                return Err(format!(
                    "invalid edit transaction data: entry {index} has an empty id, agent, or summary"
                ));
            }
            if tx.files.is_empty() {
                return Err(format!(
                    "invalid edit transaction data: entry {index} ({}) has no files",
                    tx.id
                ));
            }
            if ledger.get(&tx.id).is_some() {
                return Err(format!(
                    "invalid edit transaction data: duplicate transaction id {}",
                    tx.id
                ));
            }
            ledger.transactions.push(tx);
        }
        while ledger.transactions.len() > MAX_TRANSACTIONS {
            match ledger
                .transactions
                .iter()
                .position(|tx| tx.state.is_terminal())
            {
                Some(victim) => {
                    ledger.transactions.remove(victim);
                }
                None => {
                    return Err(format!(
                        "invalid edit transaction data: more than {MAX_TRANSACTIONS} open transactions"
                    ));
                }
            }
        }
        Ok(ledger)
    }

    /// Write the ledger to `path` atomically (temp file + fsync +
    /// rename), creating parent directories as needed.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        write_atomic(path, &self.serialize())
    }

    /// Load a ledger from `path`. Missing file → empty ledger.
    /// Corrupt/unreadable file → quarantined to
    /// `<path>.corrupt-<unix_secs>` (never deleted or overwritten by
    /// a later save), empty ledger, quarantine path recorded for
    /// [`take_last_quarantine`](Self::take_last_quarantine). Never
    /// panics; the ledger is an audit aid, not a startup blocker.
    pub fn load(path: &Path) -> Ledger {
        match std::fs::read_to_string(path) {
            Ok(text) => match Ledger::deserialize(&text) {
                Ok(ledger) => ledger,
                Err(_) => Ledger {
                    transactions: Vec::new(),
                    last_quarantine: quarantine_corrupt(path),
                },
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ledger::default(),
            Err(_) => Ledger {
                transactions: Vec::new(),
                last_quarantine: quarantine_corrupt(path),
            },
        }
    }

    /// Take the quarantine path recorded by [`load`](Self::load),
    /// clearing it so the app toasts about a corrupt file once.
    pub fn take_last_quarantine(&mut self) -> Option<PathBuf> {
        self.last_quarantine.take()
    }
}

fn normalize_list(items: Vec<String>) -> Vec<String> {
    let mut normalized: Vec<String> = Vec::new();
    for item in items {
        let item = item.trim().to_string();
        if !item.is_empty() && !normalized.contains(&item) {
            normalized.push(item);
        }
    }
    normalized
}

/// Move a corrupt ledger file aside to `<path>.corrupt-<unix_secs>`
/// (with a `-N` suffix if taken). Never deletes; `None` when `path`
/// is not a regular file or the rename fails. Mirrors `debug.rs`.
fn quarantine_corrupt(path: &Path) -> Option<PathBuf> {
    if !path.is_file() {
        return None;
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut base = path.as_os_str().to_os_string();
    base.push(format!(".corrupt-{secs}"));
    let mut candidate = PathBuf::from(&base);
    let mut n = 1u32;
    while candidate.exists() {
        let mut name = base.clone();
        name.push(format!("-{n}"));
        candidate = PathBuf::from(name);
        n += 1;
    }
    std::fs::rename(path, &candidate).ok().map(|()| candidate)
}

/// Write `contents` to `path` atomically: temp file in the same
/// directory, fsync, rename over `path`. Parent directories are
/// created; on failure the temp file is removed and any previous
/// file is left untouched. Mirrors `debug.rs` (UE-326).
fn write_atomic(path: &Path, contents: &str) -> Result<(), String> {
    use std::io::Write as _;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
    }
    let dir: &Path = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    static TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "term-ed-store".to_string());
    let tmp = dir.join(format!(".{file_name}.tmp-{}-{seq}", std::process::id()));
    let write_tmp = |tmp: &Path| -> Result<(), String> {
        let mut file = std::fs::File::create(tmp)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        file.write_all(contents.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|e| format!("cannot write {}: {e}", path.display()))
    };
    if let Err(e) = write_tmp(&tmp) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot write {}: {e}", path.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tx(id: &str, files: &[&str]) -> Transaction {
        Transaction::new(
            id,
            "coder-1",
            format!("edit via {id}"),
            files.iter().map(|f| f.to_string()).collect(),
            1_000,
        )
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "term-ed-edit-transactions-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn propose_validates_and_dedupes_files() {
        let mut ledger = Ledger::new();
        assert!(
            ledger
                .propose(tx("tx-1", &["src/a.rs", " src/a.rs ", "src/b.rs", ""]))
                .is_ok()
        );
        assert_eq!(
            ledger.get("tx-1").expect("tx-1").files,
            vec!["src/a.rs", "src/b.rs"]
        );
        assert!(ledger.propose(tx("tx-1", &["src/c.rs"])).is_err()); // duplicate id
        assert!(ledger.propose(tx("  ", &["src/c.rs"])).is_err()); // empty id
        assert!(ledger.propose(tx("tx-2", &[])).is_err()); // no files
        let mut applied = tx("tx-3", &["src/c.rs"]);
        applied.state = TxState::Applied;
        assert!(ledger.propose(applied).is_err()); // must start proposed
        assert_eq!(ledger.len(), 1);
    }

    #[test]
    fn lifecycle_transitions_are_validated() {
        let mut ledger = Ledger::new();
        ledger.propose(tx("tx-1", &["src/a.rs"])).expect("propose");
        // Cannot apply or roll back before approval.
        assert!(ledger.mark_applied("tx-1", vec![]).is_err());
        assert!(ledger.rollback("tx-1", 2_000).is_err());
        assert!(ledger.approve("missing", 2_000).is_err());
        ledger.approve("tx-1", 2_000).expect("approve");
        assert!(ledger.approve("tx-1", 2_100).is_err()); // already approved
        assert_eq!(ledger.get("tx-1").expect("tx").decided_ms, Some(2_000));
        assert!(ledger.add_verification("tx-1", "build").expect("verify"));
        assert!(!ledger.add_verification("tx-1", "build").expect("dupe"));
        ledger
            .mark_applied("tx-1", vec!["build".into(), "tests".into()])
            .expect("apply");
        let applied = ledger.get("tx-1").expect("tx");
        assert_eq!(applied.state, TxState::Applied);
        assert_eq!(applied.verification, vec!["build", "tests"]);
        assert_eq!(applied.decided_ms, Some(2_000)); // approval stamp kept
        assert!(ledger.reject("tx-1", 3_000).is_err()); // applied cannot reject
        ledger.rollback("tx-1", 3_000).expect("rollback");
        assert_eq!(ledger.get("tx-1").expect("tx").state, TxState::RolledBack);
        assert!(ledger.add_verification("tx-1", "late").is_err());
        // Reject path from proposed and approved.
        ledger
            .propose(tx("tx-2", &["src/b.rs"]))
            .expect("propose 2");
        ledger.reject("tx-2", 4_000).expect("reject proposed");
        ledger
            .propose(tx("tx-3", &["src/c.rs"]))
            .expect("propose 3");
        ledger.approve("tx-3", 4_000).expect("approve 3");
        ledger.reject("tx-3", 4_100).expect("reject approved");
        assert_eq!(ledger.count_by_state(TxState::Rejected), 2);
        assert!(ledger.open().is_empty());
    }

    #[test]
    fn conflicts_only_between_open_transactions() {
        let mut ledger = Ledger::new();
        ledger
            .propose(tx("tx-1", &["src/a.rs", "src/shared.rs"]))
            .expect("1");
        ledger.propose(tx("tx-2", &["src/shared.rs"])).expect("2");
        ledger.propose(tx("tx-3", &["src/other.rs"])).expect("3");
        ledger.approve("tx-2", 2_000).expect("approve 2");
        let conflicts = ledger.conflicts();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].file, "src/shared.rs");
        assert_eq!(conflicts[0].transaction_ids, vec!["tx-1", "tx-2"]);
        assert_eq!(ledger.conflicts_for("tx-1").len(), 1);
        assert!(ledger.conflicts_for("tx-3").is_empty());
        // Once tx-2 is applied it no longer contests the file.
        ledger
            .mark_applied("tx-2", vec!["build".into()])
            .expect("apply 2");
        assert!(ledger.conflicts().is_empty());
        // Rejected work never conflicts either.
        ledger.propose(tx("tx-4", &["src/a.rs"])).expect("4");
        assert_eq!(ledger.conflicts().len(), 1); // tx-1 vs tx-4 on src/a.rs
        ledger.reject("tx-4", 3_000).expect("reject 4");
        assert!(ledger.conflicts().is_empty());
    }

    #[test]
    fn cap_evicts_oldest_terminal_never_open() {
        let mut ledger = Ledger::new();
        for i in 0..MAX_TRANSACTIONS {
            ledger
                .propose(tx(&format!("tx-{i}"), &["src/a.rs"]))
                .expect("fill");
        }
        // Full of open work: refuse rather than drop live transactions.
        assert!(ledger.propose(tx("tx-overflow", &["src/b.rs"])).is_err());
        // Rejecting one frees a slot via eviction of that terminal entry.
        ledger.reject("tx-0", 2_000).expect("reject oldest");
        ledger
            .propose(tx("tx-overflow", &["src/b.rs"]))
            .expect("fits now");
        assert_eq!(ledger.len(), MAX_TRANSACTIONS);
        assert!(ledger.get("tx-0").is_none());
        assert!(ledger.get("tx-overflow").is_some());
    }

    #[test]
    fn lines_render_states_verification_and_conflicts() {
        let mut ledger = Ledger::new();
        assert!(ledger.lines().iter().any(|l| l.contains("no agent edits")));
        ledger
            .propose(tx("tx-1", &["src/a.rs"]).with_provenance("delegated by planner"))
            .expect("1");
        ledger.propose(tx("tx-2", &["src/a.rs"])).expect("2");
        ledger.approve("tx-2", 2_000).expect("approve");
        ledger
            .mark_applied("tx-2", vec!["build".into(), "tests".into()])
            .expect("apply");
        ledger.propose(tx("tx-3", &["src/a.rs"])).expect("3");
        let lines = ledger.lines();
        assert!(lines[0].starts_with("Edit transactions (3:"));
        assert!(
            lines.iter().any(
                |l| l.contains("[proposed] tx-1 coder-1") && l.contains("delegated by planner")
            )
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("[applied] tx-2") && l.contains("verified: build, tests"))
        );
        assert!(lines.iter().any(|l| l == "Conflicts (1):"));
        assert!(
            lines
                .iter()
                .any(|l| l == "  src/a.rs contested by tx-1, tx-3")
        );
        assert_eq!(TxState::from_slug("Rolled Back"), Some(TxState::RolledBack));
        assert_eq!(TxState::from_slug("bogus"), None);
    }

    #[test]
    fn serialize_round_trip_and_rejects_corruption() {
        let mut ledger = Ledger::new();
        ledger
            .propose(tx("tx-1", &["src/a.rs"]).with_provenance("why \"quoted\""))
            .expect("1");
        ledger.approve("tx-1", 2_000).expect("approve");
        let text = ledger.serialize();
        assert_eq!(Ledger::deserialize(&text).expect("round trip"), ledger);
        // Bare array accepted; optional fields default.
        let bare = r#"[{"id":"t","agent":"a","summary":"s","files":["f.rs"],
            "state":"proposed","created_ms":5}]"#;
        let loaded = Ledger::deserialize(bare).expect("bare");
        assert_eq!(loaded.get("t").expect("t").decided_ms, None);
        assert!(Ledger::deserialize("not json").is_err());
        assert!(Ledger::deserialize(r#"{"version":99,"transactions":[]}"#).is_err());
        // Duplicate ids, empty files, unknown state: all corruption.
        assert!(Ledger::deserialize(
            r#"[{"id":"t","agent":"a","summary":"s","files":["f"],"state":"proposed","created_ms":1},
                {"id":"t","agent":"a","summary":"s","files":["g"],"state":"proposed","created_ms":2}]"#
        )
        .is_err());
        assert!(Ledger::deserialize(
            r#"[{"id":"t","agent":"a","summary":"s","files":[],"state":"proposed","created_ms":1}]"#
        )
        .is_err());
        assert!(Ledger::deserialize(
            r#"[{"id":"t","agent":"a","summary":"s","files":["f"],"state":"flying","created_ms":1}]"#
        )
        .is_err());
    }

    #[test]
    fn save_load_round_trip_and_corrupt_quarantine() {
        let dir = temp_dir("round-trip");
        let path = dir.join("nested/edit-transactions.json");
        let mut missing = Ledger::load(&path);
        assert!(missing.is_empty());
        assert!(missing.take_last_quarantine().is_none());

        let mut ledger = Ledger::new();
        ledger.propose(tx("tx-1", &["src/a.rs"])).expect("1");
        ledger.save(&path).expect("save");
        assert_eq!(Ledger::load(&path), ledger);
        let names: Vec<String> = std::fs::read_dir(path.parent().expect("parent"))
            .expect("read dir")
            .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect();
        assert_eq!(names, vec!["edit-transactions.json".to_string()]);

        std::fs::write(&path, "[corrupt").expect("write corrupt");
        let mut loaded = Ledger::load(&path);
        assert!(loaded.is_empty());
        let quarantine = loaded.take_last_quarantine().expect("quarantine path");
        assert!(loaded.take_last_quarantine().is_none());
        assert!(
            quarantine
                .file_name()
                .map(|n| n.to_string_lossy().contains(".corrupt-"))
                .unwrap_or(false)
        );
        assert_eq!(
            std::fs::read_to_string(&quarantine).expect("quarantined bytes"),
            "[corrupt"
        );
        ledger.save(&path).expect("save after quarantine");
        assert_eq!(
            std::fs::read_to_string(&quarantine).expect("quarantine intact"),
            "[corrupt"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
