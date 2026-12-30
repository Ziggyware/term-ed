//! Modern agentic runtime capabilities for term-ed.
//!
//! The module is intentionally split into deterministic planning/context,
//! security, model/runtime layers, and model-backed cognition. Model output is
//! treated as a proposal; validation, authorization, evidence, and durable
//! state remain under term-ed's control. See `docs/ai-runtime.md` for the
//! runtime capabilities and `docs/ai-cognition.md` for CX-01…CX-20.

pub mod cognition;
pub mod cognition_http;
pub mod context;
pub mod planning;
pub mod runtime;
pub mod security;

pub use cognition::{
    CognitionEngine, CognitionModel, CognitionOperation, CognitionResponse, Evidence, ModelRequest,
};
pub use cognition_http::HttpCognitionModel;
pub use context::{
    Citation, ContextCompressor, InjectionSignal, ProvenanceLedger, QueryPlan, QueryPlanner,
    RedactReport, SourceRef, TrustBoundary, compact_messages, elide_middle, redact_text,
    redact_value,
};
pub use planning::{
    CheckResult, CheckpointStore, Confidence, Plan, PlanNode, RegressionCase, RegressionReport,
    RegressionSuite, ReviewFinding, ReviewReport, Severity, Verification, VerificationGate,
    review_prompt,
};
pub use runtime::{
    AdaptiveSampler, Conversation, ConversationStore, Consensus, ConsensusResolver, EvalCase,
    EvalHarness, EvalObservation, EvalReport, ModelProfile, ModelRouter, Proposal, RouteDecision,
    RoutingRequest, SamplingConfig,
};
pub use security::{
    AuditEvent, AuditLog, CapabilityPolicy, CircuitBreaker, FilePatch, IdempotencyGuard,
    PatchPreview, PatchTransaction,
};

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[cfg(not(windows))]
fn replace_file(temporary: &Path, path: &Path) -> Result<(), String> {
    std::fs::rename(temporary, path)
        .map_err(|e| format!("cannot replace {}: {e}", path.display()))
}

#[cfg(windows)]
fn replace_file(temporary: &Path, path: &Path) -> Result<(), String> {
    // Windows cannot rename over an existing file.  Keep a sibling backup so
    // a failed replacement restores the old state instead of losing it.
    let backup = path.with_file_name(format!(
        ".{}.backup-{}-{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("state"),
        std::process::id(),
        TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let had_previous = path.exists();
    if had_previous {
        std::fs::rename(path, &backup)
            .map_err(|e| format!("cannot back up {}: {e}", path.display()))?;
    }
    match std::fs::rename(temporary, path) {
        Ok(()) => {
            if had_previous {
                let _ = std::fs::remove_file(backup);
            }
            Ok(())
        }
        Err(error) => {
            if had_previous {
                let _ = std::fs::rename(&backup, path);
            }
            Err(format!("cannot replace {}: {error}", path.display()))
        }
    }
}

/// Write a complete file beside its destination and rename it into place.
/// The temporary file is created exclusively, flushed, and synced before the
/// rename.  Existing destination symlinks are refused.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > 64 * 1024 * 1024 {
        return Err("atomic write exceeds 64 MiB".into());
    }
    if std::fs::symlink_metadata(path)
        .is_ok_and(|metadata| metadata.file_type().is_symlink())
    {
        return Err(format!("refusing to replace symlink {}", path.display()));
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("state");
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        sequence
    ));
    let result = (|| -> Result<(), String> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|e| format!("cannot create temporary file: {e}"))?;
        file.write_all(bytes)
            .map_err(|e| format!("cannot write temporary file: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("cannot sync temporary file: {e}"))?;
        drop(file);
        replace_file(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// Shared runtime services used by the built-in worker.  Keeping them in one
/// facade makes authorization, replay protection, audit, and circuit breaking
/// available to other agent frontends without duplicating policy decisions.
pub struct Runtime {
    pub capabilities: CapabilityPolicy,
    pub audit: AuditLog,
    pub idempotency: IdempotencyGuard,
    pub circuit_breaker: CircuitBreaker,
}

impl Runtime {
    pub fn new(read_only: bool) -> Self {
        Self {
            capabilities: CapabilityPolicy::new(read_only),
            audit: AuditLog::new(4096),
            idempotency: IdempotencyGuard::new(Duration::from_secs(300)),
            circuit_breaker: CircuitBreaker::default(),
        }
    }

    pub fn authorize(
        &self,
        tool: &str,
        path: Option<&Path>,
        root: &Path,
    ) -> Result<(), String> {
        self.capabilities.authorize(tool, path, root)
    }

    /// Record a bounded telemetry event.  Payloads are redacted by `AuditLog`;
    /// callers should pass metadata rather than complete source or credentials.
    pub fn record_tool(&mut self, tool: &str, ok: bool) {
        let _ = self.audit.append(
            "tool.result",
            "builtin",
            serde_json::json!({"tool":tool,"ok":ok}),
        );
    }

    pub fn record_failure(&mut self) -> bool {
        self.circuit_breaker.record_failure()
    }

    pub fn record_success(&mut self) {
        self.circuit_breaker.record_success();
    }

    pub fn check_circuit(&mut self) -> Result<(), String> {
        self.circuit_breaker.check()
    }
}

/// A path used by checkpoint/conversation APIs is kept as `PathBuf` in their
/// public constructors; this alias documents the intended owned representation.
pub type StatePath = PathBuf;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_replaces_complete_content() {
        let root = std::env::temp_dir().join(format!("termed-ai-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let path = root.join("state.json");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn runtime_defaults_are_safe() {
        let runtime = Runtime::new(true);
        assert!(runtime.capabilities.read_only);
        assert!(runtime.audit.verify());
        assert_eq!(runtime.idempotency.len(), 0);
    }
}
