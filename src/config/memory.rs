//! Memory-hacks and retrieval configuration.
#[allow(unused_imports)]
use super::*;

/// Memory hacks for the local ONNX server: page locking, large pages,
/// memory-mapped weights, shared-memory IPC, core pinning, priority and
/// timer tuning, NUMA placement, pinned GPU buffers, prefetching and
/// index/cache protection.
///
/// Gating semantics: `admin_opt_in` is the master gate for the
/// privilege-requiring hacks (locking pages, large pages, priority
/// boost). Those run only when it is `true` *and* the one-time OS grant
/// they need is in place; without either, the server skips them and
/// loads normally. The safe hacks (mmap, shared-memory IPC, pinning
/// where the OS permits, NUMA, pinned buffers, prefetch, protection)
/// run by default with no opt-in. Every hack can be disabled
/// individually, a hack that fails degrades to the plain path instead
/// of blocking the load, and the server reports per-hack status in the
/// `memory_hacks` object of its `/healthz` body.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryHacksConfig {
    /// Master opt-in for privilege-requiring hacks (lock pages, large
    /// pages, priority boost). Default off: they also need a one-time OS
    /// grant (e.g. the lock-pages privilege / raised memlock limit), so
    /// they never engage silently. Safe hacks ignore this flag.
    pub admin_opt_in: bool,
    /// Lock weight pages in RAM so they are never paged out.
    /// Privilege-requiring: needs `admin_opt_in` plus the OS grant.
    pub lock_weights: bool,
    /// Back weights with large (2 MiB) pages to cut TLB misses.
    /// Privilege-requiring: needs `admin_opt_in` plus the OS grant.
    pub large_pages: bool,
    /// Memory-map weight files instead of reading them into heap copies,
    /// so the OS page cache is the single shared copy. Safe: on by
    /// default, no opt-in needed.
    pub mmap_weights: bool,
    /// Share weights/index with the editor and embedding session through
    /// shared memory instead of per-process copies. Safe: on by default,
    /// falls back to copies when shared memory is unavailable.
    pub shared_memory_ipc: bool,
    /// Pin inference threads to performance cores on hybrid CPUs, where
    /// the OS permits affinity without extra privilege. Safe: on by
    /// default, silently skipped where unsupported.
    pub p_core_pinning: bool,
    /// Raise server process/thread scheduling priority so decode is not
    /// preempted by background work. Privilege-requiring: needs
    /// `admin_opt_in` plus the OS grant.
    pub priority_boost: bool,
    /// Requested OS timer resolution in milliseconds (1 = finest usual
    /// setting, 0 = leave the OS default). Capped at 15, the coarsest
    /// common default. Safe: on by default where supported.
    pub timer_resolution_ms: u32,
    /// Place weights and thread pools on the NUMA node that runs them.
    /// Safe: on by default, a no-op on single-node machines.
    pub numa_aware: bool,
    /// Page-locked host buffers for GPU transfers (faster, truly async
    /// copies). Safe: on by default, falls back to pageable buffers.
    pub gpu_pinned_memory: bool,
    /// Prefetch/pre-fault weight and index pages at load so first-token
    /// latency does not pay page-in costs. Safe: on by default.
    pub prefetch: bool,
    /// Mark the loaded index/cache pages read-only/protected where the
    /// OS supports it, so stray writes fault instead of corrupting.
    /// Safe: on by default, skipped where unsupported.
    pub protect_index_and_cache: bool,
    /// Cap on locked memory in MiB when `lock_weights` engages.
    /// 0 = the server chooses its default bound from the loaded weights
    /// and index. Sanity-capped at 1 TiB by validation.
    pub max_locked_mb: u64,
}

impl Default for MemoryHacksConfig {
    fn default() -> Self {
        Self {
            admin_opt_in: false,
            lock_weights: true,
            large_pages: true,
            mmap_weights: true,
            shared_memory_ipc: true,
            p_core_pinning: true,
            priority_boost: true,
            timer_resolution_ms: 1,
            numa_aware: true,
            gpu_pinned_memory: true,
            prefetch: true,
            protect_index_and_cache: true,
            max_locked_mb: 0,
        }
    }
}


/// Document embeddings index + hybrid retrieval behaviour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RetrievalConfig {
    /// Fuse BM25 lexical ranking with dense vectors (reciprocal rank fusion).
    /// Exact-identifier recall is where pure vector search fails on code.
    pub hybrid: bool,
    /// Maximal-marginal-relevance lambda: 1 = pure relevance, 0 = pure diversity.
    pub mmr_lambda: f32,
    /// Persist the index (content-hash keyed, int8-quantized vectors) in the
    /// user config directory so re-indexing only embeds what changed.
    pub persist_index: bool,
    /// Chunk budget in bytes before a chunk is split at a line boundary.
    pub chunk_bytes: usize,
    /// Lines of overlap carried into the next chunk for context continuity.
    pub chunk_overlap_lines: usize,
    /// Minimum dense cosine score for a hit to count as related.
    pub min_score: f32,
    /// Cap hits per file so one file cannot flood the result list.
    pub max_hits_per_file: usize,
    /// Inject retrieved workspace context into agent prompts automatically.
    pub agent_context: bool,
    /// Byte budget for retrieved context injected per turn.
    pub agent_context_bytes: usize,
}

impl Default for RetrievalConfig {
    fn default() -> Self {
        Self {
            hybrid: true,
            mmr_lambda: 0.7,
            persist_index: true,
            chunk_bytes: 1200,
            chunk_overlap_lines: 2,
            min_score: 0.25,
            max_hits_per_file: 4,
            agent_context: true,
            agent_context_bytes: 12_288,
        }
    }
}

impl RetrievalConfig {
    pub fn validate(&self) -> Result<()> {
        if !(0.0..=1.0).contains(&self.mmr_lambda) || !(-1.0..=1.0).contains(&self.min_score) {
            bail!("Retrieval mmr_lambda must be 0–1 and min_score -1–1");
        }
        if !(128..=65_536).contains(&self.chunk_bytes) || self.chunk_overlap_lines > 64 {
            bail!("Retrieval chunk_bytes must be 128–65536 and overlap at most 64 lines");
        }
        if self.max_hits_per_file > 1000 || self.agent_context_bytes > 1_048_576 {
            bail!("Retrieval hit/context bounds are too large");
        }
        Ok(())
    }
}


#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn memory_hacks_default_safe_on_admin_off_and_roundtrip() {
        let memory = MemoryHacksConfig::default();
        // Privilege-requiring hacks stay gated until the explicit opt-in;
        // every individual hack defaults on so opting in engages them.
        assert!(!memory.admin_opt_in);
        assert!(memory.lock_weights && memory.large_pages && memory.priority_boost);
        // Safe hacks run by default.
        assert!(memory.mmap_weights && memory.shared_memory_ipc && memory.p_core_pinning);
        assert!(memory.numa_aware && memory.gpu_pinned_memory && memory.prefetch);
        assert!(memory.protect_index_and_cache);
        assert_eq!(memory.timer_resolution_ms, 1);
        assert_eq!(memory.max_locked_mb, 0);
        assert_eq!(OnnxConfig::default().memory, memory);
        OnnxConfig::default().validate().unwrap();
        // Nested under `memory` in the serialized ONNX config.
        let text = serde_json::to_string(&OnnxConfig::default()).unwrap();
        assert!(
            text.contains("\"memory\":{\"admin_opt_in\":false"),
            "{text}"
        );
        let back: OnnxConfig = serde_json::from_str(&text).unwrap();
        assert_eq!(back.memory, memory);
        // Settings written before the memory block existed load defaults,
        // and a partial block fills the rest from defaults.
        let old: OnnxConfig = serde_json::from_str(r#"{"precision":"q4"}"#).unwrap();
        assert_eq!(old.memory, memory);
        let partial: OnnxConfig =
            serde_json::from_str(r#"{"memory":{"admin_opt_in":true}}"#).unwrap();
        assert!(partial.memory.admin_opt_in);
        assert!(partial.memory.mmap_weights);
        assert_eq!(partial.memory.timer_resolution_ms, 1);
    }

    #[test]
    fn memory_hacks_validation_bounds_timer_and_locked_cap() {
        let mut bad = OnnxConfig::default();
        bad.memory.timer_resolution_ms = 16;
        assert!(bad.validate().is_err());
        let mut bad = OnnxConfig::default();
        bad.memory.max_locked_mb = 1_048_577;
        assert!(bad.validate().is_err());
        let mut edge = OnnxConfig::default();
        edge.memory.timer_resolution_ms = 15;
        edge.memory.max_locked_mb = 1_048_576;
        edge.validate().unwrap();
        edge.memory.timer_resolution_ms = 0;
        edge.validate().unwrap();
    }
}
