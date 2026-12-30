//! AV-21 — Paged KV Cache Allocator (with copy-on-write forks).
//!
//! On-device inference in 2026 is KV-cache-bound: the cache grows
//! linearly with context and can exceed the weights themselves
//! [1](https://v-chandra.github.io/on-device-llms/). This module is
//! the block manager a local server (termed's ONNX server) can sit
//! on: a fixed pool of fixed-size blocks with reference counting,
//! content-hash registration of *full* blocks for prefix reuse, and
//! copy-on-write `write` — forking a sequence (AV-01 futures, beam
//! alternatives, speculative branches) shares blocks until someone
//! writes, then privately copies. `alloc_many` is atomic: a sequence
//! either gets all its pages or none, so the pool never fragments
//! mid-request.
//!
//! This is **not** model routing (in flight): it allocates memory
//! for whichever model is already running.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KvStats {
    pub total_blocks: usize,
    pub used_blocks: usize,
    pub free_blocks: usize,
    /// Blocks with refcount > 1 (shared via forks).
    pub shared_blocks: usize,
    /// Blocks holding exactly `block_tokens` tokens (hashable).
    pub full_blocks: usize,
}

#[derive(Clone, Debug)]
struct Block {
    hash: Option<u64>,
    refs: usize,
    tokens: usize,
}

#[derive(Clone, Debug)]
pub struct PagedKv {
    block_tokens: usize,
    blocks: Vec<Block>,
}

impl PagedKv {
    pub fn new(block_tokens: usize, num_blocks: usize) -> Self {
        Self {
            block_tokens: block_tokens.max(1),
            blocks: (0..num_blocks)
                .map(|_| Block {
                    hash: None,
                    refs: 0,
                    tokens: 0,
                })
                .collect(),
        }
    }

    pub fn block_tokens(&self) -> usize {
        self.block_tokens
    }

    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    /// Allocate one block (lowest free id first, so reuse is
    /// deterministic), or `None` when the pool is exhausted.
    pub fn alloc(&mut self) -> Option<usize> {
        let id = self.blocks.iter().position(|b| b.refs == 0)?;
        self.blocks[id] = Block {
            hash: None,
            refs: 1,
            tokens: 0,
        };
        Some(id)
    }

    /// Atomically allocate `n` blocks: all or nothing.
    pub fn alloc_many(&mut self, n: usize) -> Option<Vec<usize>> {
        if self.stats().free_blocks < n {
            return None;
        }
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.alloc()?);
        }
        Some(out)
    }

    /// Drop one reference. At zero the block is scrubbed (hash and
    /// token count cleared) so stale content can never be reused.
    pub fn free(&mut self, id: usize) -> bool {
        match self.blocks.get_mut(id) {
            Some(block) if block.refs > 0 => {
                block.refs -= 1;
                if block.refs == 0 {
                    block.hash = None;
                    block.tokens = 0;
                }
                true
            }
            _ => false,
        }
    }

    /// Add a reference (fork/sharing). The same block id is returned
    /// as the shared handle; privacy is restored on `write`.
    pub fn retain(&mut self, id: usize) -> bool {
        match self.blocks.get_mut(id) {
            Some(block) if block.refs > 0 => {
                block.refs += 1;
                true
            }
            _ => false,
        }
    }

    /// Append tokens to an exclusively-owned block, capped at the
    /// block size. Shared blocks refuse appends (fork first).
    pub fn append(&mut self, id: usize, tokens: usize) -> bool {
        match self.blocks.get_mut(id) {
            Some(block) if block.refs == 1 => {
                block.tokens = (block.tokens + tokens).min(self.block_tokens);
                block.hash = None; // content changed under any old hash
                true
            }
            _ => false,
        }
    }

    /// Register a *full* block under its content hash so later
    /// sequences with the same prefix can reuse it. Partial blocks
    /// cannot be registered: their content is still going to change.
    pub fn register_full(&mut self, id: usize, hash: u64) -> bool {
        match self.blocks.get_mut(id) {
            Some(block) if block.refs > 0 && block.tokens == self.block_tokens => {
                block.hash = Some(hash);
                true
            }
            _ => false,
        }
    }

    /// Find a live block registered under `hash` (prefix reuse).
    pub fn lookup(&self, hash: u64) -> Option<usize> {
        self.blocks
            .iter()
            .position(|b| b.refs > 0 && b.hash == Some(hash))
    }

    /// Copy-on-write write: if the block is shared, allocate a fresh
    /// block, copy the token count, drop our reference on the shared
    /// one, and return the fresh id (now exclusively ours, stamped
    /// with `hash`). If unshared, stamp in place. `None` (state
    /// unchanged) when a copy is needed but the pool is full.
    pub fn write(&mut self, id: usize, hash: Option<u64>) -> Option<usize> {
        let (refs, tokens) = match self.blocks.get(id) {
            Some(block) if block.refs > 0 => (block.refs, block.tokens),
            _ => return None,
        };
        if refs == 1 {
            self.blocks[id].hash = hash;
            return Some(id);
        }
        let fresh = self.alloc()?;
        self.blocks[fresh].tokens = tokens;
        self.blocks[fresh].hash = hash;
        self.free(id);
        Some(fresh)
    }

    pub fn tokens_in(&self, id: usize) -> Option<usize> {
        self.blocks.get(id).filter(|b| b.refs > 0).map(|b| b.tokens)
    }

    pub fn refs_of(&self, id: usize) -> Option<usize> {
        self.blocks.get(id).map(|b| b.refs)
    }

    pub fn stats(&self) -> KvStats {
        let used = self.blocks.iter().filter(|b| b.refs > 0).count();
        KvStats {
            total_blocks: self.blocks.len(),
            used_blocks: used,
            free_blocks: self.blocks.len() - used,
            shared_blocks: self.blocks.iter().filter(|b| b.refs > 1).count(),
            full_blocks: self
                .blocks
                .iter()
                .filter(|b| b.refs > 0 && b.tokens == self.block_tokens)
                .count(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alloc_free_reuses_lowest_id_and_scrubs() {
        let mut kv = PagedKv::new(16, 4);
        let a = kv.alloc().unwrap();
        let b = kv.alloc().unwrap();
        assert_eq!((a, b), (0, 1));
        assert!(kv.append(a, 16));
        assert!(kv.register_full(a, 42));
        assert_eq!(kv.lookup(42), Some(a));
        assert!(kv.free(a));
        assert_eq!(kv.lookup(42), None);
        assert_eq!(kv.alloc(), Some(0));
    }

    #[test]
    fn alloc_many_is_atomic() {
        let mut kv = PagedKv::new(16, 3);
        assert!(kv.alloc_many(2).is_some());
        assert!(kv.alloc_many(2).is_none());
        assert_eq!(kv.stats().used_blocks, 2); // no partial theft
    }

    #[test]
    fn partial_blocks_cannot_register_and_shared_blocks_cannot_append() {
        let mut kv = PagedKv::new(16, 4);
        let a = kv.alloc().unwrap();
        assert!(kv.append(a, 4));
        assert!(!kv.register_full(a, 7)); // only 4/16 tokens
        assert!(kv.retain(a));
        assert!(!kv.append(a, 4)); // shared: must fork via write first
    }

    #[test]
    fn write_to_shared_block_copies_on_write() {
        let mut kv = PagedKv::new(16, 4);
        let a = kv.alloc().unwrap();
        assert!(kv.append(a, 16));
        assert!(kv.retain(a)); // second sequence shares block a
        let mine = kv.write(a, Some(99)).unwrap();
        assert_ne!(mine, a);
        assert_eq!(kv.tokens_in(mine), Some(16));
        assert_eq!(kv.refs_of(a), Some(1)); // other sequence keeps original
        assert_eq!(kv.lookup(99), Some(mine));
    }

    #[test]
    fn exhausted_pool_refuses_cow_without_mutating() {
        let mut kv = PagedKv::new(16, 1);
        let a = kv.alloc().unwrap();
        assert!(kv.retain(a));
        assert_eq!(kv.write(a, None), None);
        assert_eq!(kv.refs_of(a), Some(2));
    }
}
