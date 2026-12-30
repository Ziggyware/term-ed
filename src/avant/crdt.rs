//! AV-29 — RGA Sequence CRDT (offline multi-device convergence).
//!
//! The convergence core for termed's multi-device future (phone in
//! Termux, desktop at home, agent buffers in between): a
//! Replicated Growable Array. Every character is a node keyed by
//! `(counter, actor)`, parented to its insertion predecessor;
//! deletes are tombstones. Materialisation is a deterministic
//! depth-first walk (siblings by descending id), so any two
//! replicas that have seen the same operation set render the
//! identical string — in any arrival order, offline, forever. That
//! is the property a phone-first editor needs when connectivity is
//! a rumour.
//!
//! This is **not** polyphonic lanes (AV-18, who writes where) or
//! persistent conversations (storage): this is the merge kernel
//! that makes concurrent writes converge.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct OpId {
    pub counter: u64,
    pub actor: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Op {
    pub id: OpId,
    pub parent: Option<OpId>,
    pub ch: char,
    pub deleted: bool,
}

#[derive(Clone, Debug)]
struct Node {
    parent: Option<OpId>,
    ch: char,
    deleted: bool,
}

#[derive(Clone, Debug)]
pub struct Replica {
    actor: u32,
    counter: u64,
    nodes: BTreeMap<OpId, Node>,
}

impl Replica {
    pub fn new(actor: u32) -> Self {
        Self {
            actor,
            counter: 0,
            nodes: BTreeMap::new(),
        }
    }

    /// Insert `ch` after `parent` (`None` = start of buffer) and
    /// return the new operation to gossip to peers.
    pub fn insert_after(&mut self, parent: Option<OpId>, ch: char) -> Op {
        self.counter += 1;
        let op = Op {
            id: OpId {
                counter: self.counter,
                actor: self.actor,
            },
            parent,
            ch,
            deleted: false,
        };
        self.apply(op.clone());
        op
    }

    /// Append at the end of the current visible buffer.
    pub fn push(&mut self, ch: char) -> Op {
        let parent = self.visible_ids().last().copied();
        self.insert_after(parent, ch)
    }

    /// Tombstone a character. Returns the op to gossip.
    pub fn delete(&mut self, id: OpId) -> Option<Op> {
        let node = self.nodes.get_mut(&id)?;
        node.deleted = true;
        Some(Op {
            id,
            parent: node.parent,
            ch: node.ch,
            deleted: true,
        })
    }

    /// Apply a (possibly duplicated, possibly reordered) remote op.
    pub fn apply(&mut self, op: Op) {
        self.nodes.entry(op.id).or_insert(Node {
            parent: op.parent,
            ch: op.ch,
            deleted: op.deleted,
        });
        // A delete arriving after its insert still tombstones.
        if op.deleted {
            if let Some(node) = self.nodes.get_mut(&op.id) {
                node.deleted = true;
            }
        }
    }

    pub fn ops(&self) -> Vec<Op> {
        self.nodes
            .iter()
            .map(|(id, node)| Op {
                id: *id,
                parent: node.parent,
                ch: node.ch,
                deleted: node.deleted,
            })
            .collect()
    }

    /// Ids of visible characters in buffer order.
    pub fn visible_ids(&self) -> Vec<OpId> {
        let mut out = Vec::new();
        self.walk(None, &mut out);
        out
    }

    pub fn value(&self) -> String {
        self.visible_ids()
            .iter()
            .filter_map(|id| self.nodes.get(id))
            .map(|node| node.ch)
            .collect()
    }

    pub fn len(&self) -> usize {
        self.visible_ids().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn children_of(&self, parent: Option<OpId>) -> Vec<OpId> {
        let mut children: Vec<OpId> = self
            .nodes
            .iter()
            .filter(|(_, node)| node.parent == parent)
            .map(|(id, _)| *id)
            .collect();
        children.sort_by(|a, b| b.cmp(a)); // descending id: RGA order
        children
    }

    fn walk(&self, parent: Option<OpId>, out: &mut Vec<OpId>) {
        for child in self.children_of(parent) {
            if let Some(node) = self.nodes.get(&child) {
                if !node.deleted {
                    out.push(child);
                }
            }
            self.walk(Some(child), out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_text(replica: &mut Replica, text: &str) -> Vec<Op> {
        text.chars().map(|c| replica.push(c)).collect()
    }

    #[test]
    fn sequential_typing_reads_back() {
        let mut r = Replica::new(1);
        type_text(&mut r, "hello");
        assert_eq!(r.value(), "hello");
        assert_eq!(r.len(), 5);
    }

    #[test]
    fn concurrent_replicas_converge_in_any_order() {
        let mut a = Replica::new(1);
        let mut b = Replica::new(2);
        // Shared start: "ab" typed by a, synced to b.
        let start_ops = type_text(&mut a, "ab");
        for op in &start_ops {
            b.apply(op.clone());
        }
        let a_head = a.visible_ids()[0];
        // Concurrent inserts after the same parent ('a').
        let op_a = a.insert_after(Some(a_head), 'X');
        let op_b = b.insert_after(Some(a_head), 'Y');
        // Exchange in opposite orders.
        a.apply(op_b);
        b.apply(op_a);
        assert_eq!(a.value(), b.value());
        // Descending (counter, actor) siblings: X(3,1) > b(2,1) > Y(1,2).
        assert_eq!(a.value(), "aXbY");

        // Full op-set replay into a fresh replica, reversed order.
        let mut c = Replica::new(9);
        let mut all = a.ops();
        all.reverse();
        for op in all {
            c.apply(op);
        }
        assert_eq!(c.value(), "aXbY");
    }

    #[test]
    fn deletes_tombstone_and_converge() {
        let mut a = Replica::new(1);
        let ops = type_text(&mut a, "abc");
        let mut b = Replica::new(2);
        for op in &ops {
            b.apply(op.clone());
        }
        let middle = a.visible_ids()[1];
        let delete_op = a.delete(middle).unwrap();
        b.apply(delete_op);
        assert_eq!(a.value(), "ac");
        assert_eq!(b.value(), "ac");
    }

    #[test]
    fn duplicate_delivery_is_idempotent() {
        let mut a = Replica::new(1);
        let ops = type_text(&mut a, "hi");
        let mut b = Replica::new(2);
        for op in &ops {
            b.apply(op.clone());
            b.apply(op.clone());
        }
        assert_eq!(b.value(), "hi");
        assert_eq!(b.ops().len(), 2);
    }
}
