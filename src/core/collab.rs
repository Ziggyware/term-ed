//! Collaboration foundation: presence, operational transform, and
//! anchored comment threads, shared by the TUI and the desktop UI.
//!
//! This module is the transport-free core of multi-user editing. It owns
//! three things and nothing else (no sockets, no rendering toolkit):
//!
//! - [`PresenceStore`] — who is here: peer id/name/color, cursor and
//!   selection per file, heartbeat timestamps with TTL expiry, and
//!   plain-text render rows both surfaces can paint verbatim.
//! - [`TextOp`] — single insert/delete operations over a document, with
//!   [`transform`] / [`transform_pair`] (operational transform so two
//!   concurrent edits converge), [`apply_op`], [`compose`] (fold a
//!   sequential pair into fewer ops), and [`invert_op`] for undo.
//! - [`ThreadStore`] — comment threads anchored to inclusive line
//!   ranges in a file, with create/reply/resolve, anchor shifting when
//!   lines are inserted or deleted above/inside the range, and a
//!   tab-separated line format that round-trips through
//!   [`ThreadStore::to_lines`] / [`ThreadStore::from_lines`] for
//!   persistence in a sidecar file.
//!
//! Positions in [`TextOp`] are **character offsets** (Unicode scalar
//! values), not bytes, so an op produced on one surface applies
//! identically on the other regardless of encoding details. Line
//! numbers everywhere are 0-based; render rows convert to 1-based for
//! humans. Timestamps are caller-supplied milliseconds (any monotonic
//! or wall clock the caller already uses) — this module never reads a
//! clock itself, which keeps expiry deterministic and testable.

use std::collections::BTreeMap;

// ---------------------------------------------------------------------------
// Presence
// ---------------------------------------------------------------------------

/// Default heartbeat TTL: a peer silent for this long is considered gone.
pub const DEFAULT_PRESENCE_TTL_MS: u64 = 15_000;

/// Cursor/selection colors assigned deterministically from the peer id,
/// so every client paints the same peer the same color without any
/// negotiation. Values are `0xRRGGBB`.
pub const PEER_COLORS: [u32; 12] = [
    0xE06C75, // red
    0x98C379, // green
    0x61AFEF, // blue
    0xE5C07B, // yellow
    0xC678DD, // purple
    0x56B6C2, // cyan
    0xD19A66, // orange
    0xFF7EB6, // pink
    0x7EE787, // mint
    0x79C0FF, // sky
    0xFFA657, // amber
    0xA5D6FF, // ice
];

/// Deterministic color for a peer id (FNV-1a over the id bytes).
pub fn color_for_id(id: &str) -> u32 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in id.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    PEER_COLORS[(hash % PEER_COLORS.len() as u64) as usize]
}

/// A 0-based line/column position. Columns are character columns.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CursorPos {
    pub line: usize,
    pub col: usize,
}

impl CursorPos {
    pub fn new(line: usize, col: usize) -> Self {
        CursorPos { line, col }
    }
}

/// A selection as anchor/head, exactly as the peer reports it. Use
/// [`Selection::normalized`] for the ordered (start, end) pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Selection {
    pub anchor: CursorPos,
    pub head: CursorPos,
}

impl Selection {
    pub fn new(anchor: CursorPos, head: CursorPos) -> Self {
        Selection { anchor, head }
    }

    /// Ordered `(start, end)` with `start <= end`.
    pub fn normalized(&self) -> (CursorPos, CursorPos) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// Number of lines the selection touches (1 for a single-line span).
    pub fn line_span(&self) -> usize {
        let (start, end) = self.normalized();
        end.line - start.line + 1
    }
}

/// One collaborator as last reported by their client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    /// Stable unique id (also the OT tie-break key and color seed).
    pub id: String,
    /// Display name.
    pub name: String,
    /// `0xRRGGBB` cursor/selection color.
    pub color: u32,
    /// File the peer is currently looking at, if any.
    pub file: Option<String>,
    /// Cursor position within `file`.
    pub cursor: CursorPos,
    /// Current selection, if non-empty on their side.
    pub selection: Option<Selection>,
    /// Caller-clock milliseconds of the last heartbeat/update.
    pub last_seen_ms: u64,
}

impl Peer {
    /// A peer with the deterministic color for `id`, no file yet.
    pub fn new(id: impl Into<String>, name: impl Into<String>, now_ms: u64) -> Self {
        let id = id.into();
        Peer {
            color: color_for_id(&id),
            id,
            name: name.into(),
            file: None,
            cursor: CursorPos::default(),
            selection: None,
            last_seen_ms: now_ms,
        }
    }

    /// `#rrggbb` form of [`Peer::color`] for surfaces that want CSS-ish
    /// text.
    pub fn color_hex(&self) -> String {
        format!("#{:06x}", self.color & 0x00FF_FFFF)
    }

    /// Up-to-two-letter avatar initials from the display name.
    pub fn initials(&self) -> String {
        let mut out = String::new();
        for word in self.name.split_whitespace() {
            if let Some(c) = word.chars().next() {
                out.extend(c.to_uppercase());
            }
            if out.chars().count() >= 2 {
                break;
            }
        }
        if out.is_empty() {
            out.push('?');
        }
        out
    }
}

/// All known peers, keyed by id, with heartbeat expiry.
#[derive(Debug, Clone)]
pub struct PresenceStore {
    peers: BTreeMap<String, Peer>,
    ttl_ms: u64,
}

impl Default for PresenceStore {
    fn default() -> Self {
        PresenceStore::new()
    }
}

impl PresenceStore {
    pub fn new() -> Self {
        PresenceStore::with_ttl(DEFAULT_PRESENCE_TTL_MS)
    }

    pub fn with_ttl(ttl_ms: u64) -> Self {
        PresenceStore {
            peers: BTreeMap::new(),
            ttl_ms,
        }
    }

    pub fn ttl_ms(&self) -> u64 {
        self.ttl_ms
    }

    /// Insert or replace a peer wholesale (join, or a full state sync).
    pub fn upsert(&mut self, peer: Peer) {
        self.peers.insert(peer.id.clone(), peer);
    }

    pub fn get(&self, id: &str) -> Option<&Peer> {
        self.peers.get(id)
    }

    pub fn remove(&mut self, id: &str) -> Option<Peer> {
        self.peers.remove(id)
    }

    /// Number of peers known, including not-yet-expired stale ones.
    pub fn len(&self) -> usize {
        self.peers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.peers.is_empty()
    }

    /// Refresh a peer's heartbeat. Returns false for an unknown id
    /// (the caller should then request a full state sync / re-join).
    pub fn heartbeat(&mut self, id: &str, now_ms: u64) -> bool {
        match self.peers.get_mut(id) {
            Some(peer) => {
                peer.last_seen_ms = now_ms;
                true
            }
            None => false,
        }
    }

    /// Move a peer's cursor/selection (also counts as a heartbeat).
    /// Returns false for an unknown id.
    pub fn update_cursor(
        &mut self,
        id: &str,
        file: Option<String>,
        cursor: CursorPos,
        selection: Option<Selection>,
        now_ms: u64,
    ) -> bool {
        match self.peers.get_mut(id) {
            Some(peer) => {
                peer.file = file;
                peer.cursor = cursor;
                peer.selection = selection.filter(|s| !s.is_empty());
                peer.last_seen_ms = now_ms;
                true
            }
            None => false,
        }
    }

    /// True when `peer`'s last heartbeat is within the TTL of `now_ms`.
    /// A heartbeat timestamped in the future (clock skew) counts alive.
    pub fn is_alive(&self, peer: &Peer, now_ms: u64) -> bool {
        now_ms.saturating_sub(peer.last_seen_ms) <= self.ttl_ms
    }

    /// Drop every peer whose heartbeat has expired at `now_ms`.
    /// Returns the removed ids, sorted (BTreeMap order).
    pub fn expire(&mut self, now_ms: u64) -> Vec<String> {
        let ttl = self.ttl_ms;
        let dead: Vec<String> = self
            .peers
            .values()
            .filter(|p| now_ms.saturating_sub(p.last_seen_ms) > ttl)
            .map(|p| p.id.clone())
            .collect();
        for id in &dead {
            self.peers.remove(id);
        }
        dead
    }

    /// Live peers at `now_ms`, sorted by display name then id — the
    /// order both surfaces list them in.
    pub fn alive(&self, now_ms: u64) -> Vec<&Peer> {
        let mut out: Vec<&Peer> = self
            .peers
            .values()
            .filter(|p| self.is_alive(p, now_ms))
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        out
    }

    /// Live peers currently viewing `file`, same order as
    /// [`PresenceStore::alive`].
    pub fn alive_in_file(&self, file: &str, now_ms: u64) -> Vec<&Peer> {
        self.alive(now_ms)
            .into_iter()
            .filter(|p| p.file.as_deref() == Some(file))
            .collect()
    }

    /// One display row per live peer, e.g.
    /// `● Alice — src/main.rs:12:4 (3 lines selected)`.
    /// Positions are rendered 1-based.
    pub fn render_rows(&self, now_ms: u64) -> Vec<String> {
        self.alive(now_ms)
            .into_iter()
            .map(|peer| {
                let mut row = format!("● {} {}", peer.initials(), peer.name);
                match &peer.file {
                    Some(file) => {
                        row.push_str(&format!(
                            " — {file}:{}:{}",
                            peer.cursor.line + 1,
                            peer.cursor.col + 1
                        ));
                    }
                    None => row.push_str(" — (no file)"),
                }
                if let Some(sel) = &peer.selection {
                    let span = sel.line_span();
                    if span > 1 {
                        row.push_str(&format!(" ({span} lines selected)"));
                    } else {
                        row.push_str(" (selection)");
                    }
                }
                row
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Operational transform
// ---------------------------------------------------------------------------

/// One text edit. Positions/lengths are in **characters**.
///
/// `author` is the originating peer id: it is the deterministic
/// tie-break for two inserts at the same position, so every client
/// orders concurrent inserts identically and documents converge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextOp {
    Insert {
        pos: usize,
        text: String,
        author: String,
    },
    Delete {
        pos: usize,
        len: usize,
        author: String,
    },
    /// The identity edit (what a fully-overlapped delete transforms to).
    Noop {
        author: String,
    },
}

impl TextOp {
    pub fn insert(pos: usize, text: impl Into<String>, author: impl Into<String>) -> Self {
        TextOp::Insert {
            pos,
            text: text.into(),
            author: author.into(),
        }
    }

    pub fn delete(pos: usize, len: usize, author: impl Into<String>) -> Self {
        TextOp::Delete {
            pos,
            len,
            author: author.into(),
        }
    }

    pub fn noop(author: impl Into<String>) -> Self {
        TextOp::Noop {
            author: author.into(),
        }
    }

    pub fn author(&self) -> &str {
        match self {
            TextOp::Insert { author, .. }
            | TextOp::Delete { author, .. }
            | TextOp::Noop { author } => author,
        }
    }

    pub fn is_noop(&self) -> bool {
        match self {
            TextOp::Noop { .. } => true,
            TextOp::Insert { text, .. } => text.is_empty(),
            TextOp::Delete { len, .. } => *len == 0,
        }
    }

    /// Character length this op inserts (0 for delete/noop).
    pub fn inserted_len(&self) -> usize {
        match self {
            TextOp::Insert { text, .. } => text.chars().count(),
            _ => 0,
        }
    }

    /// Net character-count change applied to the document.
    pub fn delta(&self) -> i64 {
        match self {
            TextOp::Insert { .. } => self.inserted_len() as i64,
            TextOp::Delete { len, .. } => -(*len as i64),
            TextOp::Noop { .. } => 0,
        }
    }
}

/// Apply `op` to `doc`, returning the new document. Errors (rather
/// than clamping) when the op is out of bounds for `doc`: an
/// out-of-bounds op means the peers' documents have already diverged,
/// and silently clamping would hide that.
pub fn apply_op(doc: &str, op: &TextOp) -> Result<String, String> {
    let chars: Vec<char> = doc.chars().collect();
    match op {
        TextOp::Noop { .. } => Ok(doc.to_string()),
        TextOp::Insert { pos, text, .. } => {
            if *pos > chars.len() {
                return Err(format!(
                    "insert at char {pos} is past end of document ({} chars)",
                    chars.len()
                ));
            }
            let mut out: String = chars[..*pos].iter().collect();
            out.push_str(text);
            out.extend(&chars[*pos..]);
            Ok(out)
        }
        TextOp::Delete { pos, len, .. } => {
            if pos.checked_add(*len).map_or(true, |end| end > chars.len()) {
                return Err(format!(
                    "delete of {len} chars at {pos} exceeds document ({} chars)",
                    chars.len()
                ));
            }
            let mut out: String = chars[..*pos].iter().collect();
            out.extend(&chars[pos + len..]);
            Ok(out)
        }
    }
}

/// Apply a sequence of ops in order.
pub fn apply_ops(doc: &str, ops: &[TextOp]) -> Result<String, String> {
    let mut current = doc.to_string();
    for op in ops {
        current = apply_op(&current, op)?;
    }
    Ok(current)
}

/// The inverse of `op` with respect to the document state *before*
/// `op` was applied — applying the result afterwards undoes `op`.
pub fn invert_op(doc_before: &str, op: &TextOp) -> Result<TextOp, String> {
    match op {
        TextOp::Noop { author } => Ok(TextOp::noop(author.clone())),
        TextOp::Insert { pos, text, author } => {
            Ok(TextOp::delete(*pos, text.chars().count(), author.clone()))
        }
        TextOp::Delete { pos, len, author } => {
            let chars: Vec<char> = doc_before.chars().collect();
            if pos.checked_add(*len).map_or(true, |end| end > chars.len()) {
                return Err(format!(
                    "cannot invert delete of {len} chars at {pos}: document has {} chars",
                    chars.len()
                ));
            }
            let removed: String = chars[*pos..pos + len].iter().collect();
            Ok(TextOp::insert(*pos, removed, author.clone()))
        }
    }
}

/// Transform `op` so it can be applied **after** the concurrent
/// `against` op, preserving `op`'s intent. Both ops must have been
/// authored against the same document state.
///
/// Policy choices (identical on every client, which is what makes
/// convergence hold):
/// - Insert vs insert at the same position: ordered by
///   `(author, text)`; the greater key lands after the lesser.
/// - Insert strictly inside a concurrently deleted range: the delete
///   wins and the insert becomes a noop. Inserts at either boundary
///   of the deleted range survive.
/// - Delete vs delete: the overlapping portion is removed from the
///   transformed delete (it is already gone); a fully overlapped
///   delete becomes a noop.
pub fn transform(op: &TextOp, against: &TextOp) -> TextOp {
    if op.is_noop() || against.is_noop() {
        return op.clone();
    }
    match (op, against) {
        (
            TextOp::Insert { pos, text, author },
            TextOp::Insert {
                pos: other_pos,
                text: other_text,
                author: other_author,
            },
        ) => {
            let shift = pos > other_pos
                || (pos == other_pos
                    && (author.as_str(), text.as_str())
                        > (other_author.as_str(), other_text.as_str()));
            TextOp::insert(
                if shift {
                    pos + other_text.chars().count()
                } else {
                    *pos
                },
                text.clone(),
                author.clone(),
            )
        }
        (
            TextOp::Insert { pos, text, author },
            TextOp::Delete {
                pos: del_pos,
                len: del_len,
                ..
            },
        ) => {
            let del_end = del_pos + del_len;
            if *pos <= *del_pos {
                op.clone()
            } else if *pos >= del_end {
                TextOp::insert(pos - del_len, text.clone(), author.clone())
            } else {
                // Strictly inside the deleted range: delete wins.
                TextOp::noop(author.clone())
            }
        }
        (
            TextOp::Delete { pos, len, author },
            TextOp::Insert {
                pos: ins_pos,
                text: ins_text,
                ..
            },
        ) => {
            let ins_len = ins_text.chars().count();
            if *ins_pos <= *pos {
                TextOp::delete(pos + ins_len, *len, author.clone())
            } else if *ins_pos < pos + len {
                // Insert landed inside the range being deleted; the
                // delete-wins policy means the range grows to cover it
                // (mirrors insert-vs-delete above).
                TextOp::delete(*pos, len + ins_len, author.clone())
            } else {
                op.clone()
            }
        }
        (
            TextOp::Delete { pos, len, author },
            TextOp::Delete {
                pos: other_pos,
                len: other_len,
                ..
            },
        ) => {
            let end = pos + len;
            let other_end = other_pos + other_len;
            let overlap_start = (*pos).max(*other_pos);
            let overlap_end = end.min(other_end);
            let overlap = overlap_end.saturating_sub(overlap_start);
            let new_len = len - overlap;
            if new_len == 0 {
                return TextOp::noop(author.clone());
            }
            let new_pos = if *pos <= *other_pos {
                *pos
            } else if *pos >= other_end {
                pos - other_len
            } else {
                *other_pos
            };
            TextOp::delete(new_pos, new_len, author.clone())
        }
        // Noop arms are handled by the is_noop early return above;
        // these keep the match exhaustive without unreachable!().
        (TextOp::Noop { .. }, _) | (_, TextOp::Noop { .. }) => op.clone(),
    }
}

/// Transform a concurrent pair both ways: returns `(a_after_b,
/// b_after_a)`. Convergence invariant: for any document both ops were
/// authored against, `apply(apply(doc, a), b_after_a)` equals
/// `apply(apply(doc, b), a_after_b)`.
pub fn transform_pair(a: &TextOp, b: &TextOp) -> (TextOp, TextOp) {
    (transform(a, b), transform(b, a))
}

/// Fold two **sequential** ops (`second` was authored against the
/// document after `first`) into an equivalent shorter op list, for
/// history compaction / wire batching. Adjacent same-author inserts
/// and deletes merge; an insert later deleted (wholly or partly)
/// shrinks or vanishes. Anything that cannot merge safely is returned
/// as `[first, second]` unchanged — compose never changes meaning.
pub fn compose(first: &TextOp, second: &TextOp) -> Vec<TextOp> {
    if first.is_noop() {
        return vec![second.clone()];
    }
    if second.is_noop() {
        return vec![first.clone()];
    }
    match (first, second) {
        (
            TextOp::Insert {
                pos,
                text,
                author,
            },
            TextOp::Insert {
                pos: pos2,
                text: text2,
                author: author2,
            },
        ) if author == author2 => {
            let first_len = text.chars().count();
            if *pos2 >= *pos && *pos2 <= pos + first_len {
                // Second insert lands inside (or at either edge of)
                // the first: splice it into the inserted text.
                let at = pos2 - pos;
                let mut merged: String = text.chars().take(at).collect();
                merged.push_str(text2);
                merged.extend(text.chars().skip(at));
                return vec![TextOp::insert(*pos, merged, author.clone())];
            }
            vec![first.clone(), second.clone()]
        }
        (
            TextOp::Delete { pos, len, author },
            TextOp::Delete {
                pos: pos2,
                len: len2,
                author: author2,
            },
        ) if author == author2 => {
            if pos2 == pos {
                // Deleting forward twice from the same spot.
                return vec![TextOp::delete(*pos, len + len2, author.clone())];
            }
            if pos2 + len2 == *pos {
                // Second delete ends exactly where the first began
                // (backspacing across the seam).
                return vec![TextOp::delete(*pos2, len + len2, author.clone())];
            }
            vec![first.clone(), second.clone()]
        }
        (
            TextOp::Insert {
                pos,
                text,
                author,
            },
            TextOp::Delete {
                pos: del_pos,
                len: del_len,
                author: del_author,
            },
        ) if author == del_author => {
            let ins_len = text.chars().count();
            let ins_end = pos + ins_len;
            let del_end = del_pos + del_len;
            if *del_pos >= *pos && del_end <= ins_end {
                // Delete entirely inside the inserted text.
                let keep_before: String =
                    text.chars().take(del_pos - pos).collect();
                let keep_after: String =
                    text.chars().skip(del_end - pos).collect();
                let merged = format!("{keep_before}{keep_after}");
                if merged.is_empty() {
                    return vec![TextOp::noop(author.clone())];
                }
                return vec![TextOp::insert(*pos, merged, author.clone())];
            }
            if *del_pos <= *pos && del_end >= ins_end {
                // Delete covers the whole insert and more: net effect
                // is a smaller delete of pre-existing text.
                let net_len = del_len - ins_len;
                if net_len == 0 {
                    return vec![TextOp::noop(author.clone())];
                }
                return vec![TextOp::delete(*del_pos, net_len, author.clone())];
            }
            vec![first.clone(), second.clone()]
        }
        _ => vec![first.clone(), second.clone()],
    }
}

/// Where a character offset ends up after `op` is applied — for
/// keeping remote cursors/selections glued to their text. An insert
/// exactly at `offset` pushes the offset after the inserted text when
/// `bias_after` is true (typical for a cursor at the insertion point
/// owned by the inserter) and leaves it before when false (typical
/// for other peers' cursors). Offsets inside a deleted range clamp
/// to the deletion start.
pub fn shift_offset(offset: usize, op: &TextOp, bias_after: bool) -> usize {
    match op {
        TextOp::Noop { .. } => offset,
        TextOp::Insert { pos, text, .. } => {
            if offset > *pos || (offset == *pos && bias_after) {
                offset + text.chars().count()
            } else {
                offset
            }
        }
        TextOp::Delete { pos, len, .. } => {
            if offset <= *pos {
                offset
            } else if offset >= pos + len {
                offset - len
            } else {
                *pos
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Comment threads
// ---------------------------------------------------------------------------

/// One message in a [`CommentThread`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub id: u64,
    pub author: String,
    pub body: String,
    pub created_ms: u64,
}

/// A discussion anchored to an inclusive 0-based line range in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentThread {
    pub id: u64,
    pub file: String,
    /// First anchored line (0-based, inclusive).
    pub start_line: usize,
    /// Last anchored line (0-based, inclusive, `>= start_line`).
    pub end_line: usize,
    pub resolved: bool,
    /// True when every anchored line was deleted; the thread is kept
    /// (history matters) but no longer points at live code.
    pub orphaned: bool,
    /// Messages in chronological order; never empty for a stored
    /// thread (creation requires an opening comment).
    pub comments: Vec<Comment>,
}

impl CommentThread {
    /// Short label: the opening comment's first line, truncated.
    pub fn title(&self) -> String {
        let first = self
            .comments
            .first()
            .map(|c| c.body.lines().next().unwrap_or(""))
            .unwrap_or("");
        let mut title: String = first.chars().take(60).collect();
        if first.chars().count() > 60 {
            title.push('…');
        }
        if title.is_empty() {
            title.push_str("(no comment)");
        }
        title
    }

    /// True when `line` (0-based) falls inside the anchor range.
    pub fn covers_line(&self, line: usize) -> bool {
        !self.orphaned && line >= self.start_line && line <= self.end_line
    }
}

/// All comment threads for a workspace, with anchor maintenance and
/// line-format persistence.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadStore {
    threads: Vec<CommentThread>,
    next_thread_id: u64,
    next_comment_id: u64,
}

impl ThreadStore {
    pub fn new() -> Self {
        ThreadStore {
            threads: Vec::new(),
            next_thread_id: 1,
            next_comment_id: 1,
        }
    }

    pub fn len(&self) -> usize {
        self.threads.len()
    }

    pub fn is_empty(&self) -> bool {
        self.threads.is_empty()
    }

    pub fn get(&self, thread_id: u64) -> Option<&CommentThread> {
        self.threads.iter().find(|t| t.id == thread_id)
    }

    /// Open a thread on `file` lines `start_line..=end_line`
    /// (0-based; order is normalized) with an opening comment.
    /// Returns the new thread id.
    pub fn create(
        &mut self,
        file: impl Into<String>,
        start_line: usize,
        end_line: usize,
        author: impl Into<String>,
        body: impl Into<String>,
        now_ms: u64,
    ) -> u64 {
        let thread_id = self.next_thread_id;
        self.next_thread_id += 1;
        let comment_id = self.next_comment_id;
        self.next_comment_id += 1;
        self.threads.push(CommentThread {
            id: thread_id,
            file: file.into(),
            start_line: start_line.min(end_line),
            end_line: start_line.max(end_line),
            resolved: false,
            orphaned: false,
            comments: vec![Comment {
                id: comment_id,
                author: author.into(),
                body: body.into(),
                created_ms: now_ms,
            }],
        });
        thread_id
    }

    /// Append a reply. Returns the comment id, or `None` for an
    /// unknown thread. Replying to a resolved thread does not reopen
    /// it — that is an explicit [`ThreadStore::set_resolved`] call.
    pub fn reply(
        &mut self,
        thread_id: u64,
        author: impl Into<String>,
        body: impl Into<String>,
        now_ms: u64,
    ) -> Option<u64> {
        let comment_id = self.next_comment_id;
        let thread = self.threads.iter_mut().find(|t| t.id == thread_id)?;
        thread.comments.push(Comment {
            id: comment_id,
            author: author.into(),
            body: body.into(),
            created_ms: now_ms,
        });
        self.next_comment_id += 1;
        Some(comment_id)
    }

    /// Resolve (`true`) or reopen (`false`) a thread.
    pub fn set_resolved(&mut self, thread_id: u64, resolved: bool) -> bool {
        match self.threads.iter_mut().find(|t| t.id == thread_id) {
            Some(thread) => {
                thread.resolved = resolved;
                true
            }
            None => false,
        }
    }

    /// Delete a thread outright. Returns false for an unknown id.
    pub fn remove(&mut self, thread_id: u64) -> bool {
        let before = self.threads.len();
        self.threads.retain(|t| t.id != thread_id);
        self.threads.len() != before
    }

    /// Threads on `file`, ordered by anchor start then id.
    pub fn threads_for_file(&self, file: &str) -> Vec<&CommentThread> {
        let mut out: Vec<&CommentThread> =
            self.threads.iter().filter(|t| t.file == file).collect();
        out.sort_by(|a, b| {
            a.start_line
                .cmp(&b.start_line)
                .then_with(|| a.id.cmp(&b.id))
        });
        out
    }

    /// Unresolved, non-orphaned threads (optionally only on `file`).
    pub fn open_threads(&self, file: Option<&str>) -> Vec<&CommentThread> {
        self.threads
            .iter()
            .filter(|t| !t.resolved && !t.orphaned)
            .filter(|t| file.map_or(true, |f| t.file == f))
            .collect()
    }

    pub fn open_count(&self, file: Option<&str>) -> usize {
        self.open_threads(file).len()
    }

    /// Threads whose anchor covers `line` (0-based) in `file` — what
    /// a gutter marker / hover needs.
    pub fn threads_at_line(&self, file: &str, line: usize) -> Vec<&CommentThread> {
        self.threads_for_file(file)
            .into_iter()
            .filter(|t| t.covers_line(line))
            .collect()
    }

    /// Shift anchors for `count` lines inserted at `at_line` in
    /// `file` (the new lines occupy `at_line..at_line + count`).
    /// Insertion at or above a thread's first line pushes the whole
    /// thread down (it stays glued to its original first line);
    /// insertion strictly inside the range grows the range.
    pub fn shift_for_insert(&mut self, file: &str, at_line: usize, count: usize) {
        if count == 0 {
            return;
        }
        for thread in self.threads.iter_mut().filter(|t| t.file == file) {
            if thread.orphaned {
                continue;
            }
            if at_line <= thread.start_line {
                thread.start_line += count;
                thread.end_line += count;
            } else if at_line <= thread.end_line {
                thread.end_line += count;
            }
        }
    }

    /// Shift anchors for `count` lines deleted starting at `at_line`
    /// in `file` (the removed lines are `at_line..at_line + count`).
    /// Threads below move up; partially overlapped threads shrink to
    /// their surviving lines; a thread whose lines are all deleted
    /// becomes orphaned, anchored at the deletion point.
    pub fn shift_for_delete(&mut self, file: &str, at_line: usize, count: usize) {
        if count == 0 {
            return;
        }
        let del_end = at_line + count; // exclusive
        for thread in self.threads.iter_mut().filter(|t| t.file == file) {
            if thread.orphaned {
                continue;
            }
            if del_end <= thread.start_line {
                thread.start_line -= count;
                thread.end_line -= count;
                continue;
            }
            if at_line > thread.end_line {
                continue;
            }
            // Overlap: map surviving anchored lines to new numbers.
            let mut survivors: Vec<usize> = Vec::new();
            for line in thread.start_line..=thread.end_line {
                if line < at_line {
                    survivors.push(line);
                } else if line >= del_end {
                    survivors.push(line - count);
                }
            }
            match (survivors.first(), survivors.last()) {
                (Some(&first), Some(&last)) => {
                    thread.start_line = first;
                    thread.end_line = last;
                }
                _ => {
                    thread.orphaned = true;
                    thread.start_line = at_line;
                    thread.end_line = at_line;
                }
            }
        }
    }

    /// Shift anchors for a replace-style line edit: `removed` lines
    /// at `at_line` replaced by `inserted` new lines.
    pub fn apply_line_edit(
        &mut self,
        file: &str,
        at_line: usize,
        removed: usize,
        inserted: usize,
    ) {
        self.shift_for_delete(file, at_line, removed);
        self.shift_for_insert(file, at_line, inserted);
    }

    /// Serialize to the persistence line format: one tab-separated
    /// record per line, fields escaped (`\\`, `\t`, `\n`, `\r`):
    ///
    /// ```text
    /// thread\t<id>\t<file>\t<start>\t<end>\t<resolved 0/1>\t<orphaned 0/1>
    /// comment\t<thread-id>\t<id>\t<author>\t<created-ms>\t<body>
    /// ```
    pub fn to_lines(&self) -> String {
        let mut out = String::new();
        for thread in &self.threads {
            out.push_str(&format!(
                "thread\t{}\t{}\t{}\t{}\t{}\t{}\n",
                thread.id,
                escape_field(&thread.file),
                thread.start_line,
                thread.end_line,
                u8::from(thread.resolved),
                u8::from(thread.orphaned),
            ));
            for comment in &thread.comments {
                out.push_str(&format!(
                    "comment\t{}\t{}\t{}\t{}\t{}\n",
                    thread.id,
                    comment.id,
                    escape_field(&comment.author),
                    comment.created_ms,
                    escape_field(&comment.body),
                ));
            }
        }
        out
    }

    /// Parse [`ThreadStore::to_lines`] output. Blank lines are
    /// ignored; anything malformed is an error naming the line, never
    /// a silently dropped thread. Id counters resume past the
    /// largest id seen, so new threads never collide with loaded ones.
    pub fn from_lines(text: &str) -> Result<ThreadStore, String> {
        let mut store = ThreadStore::new();
        for (index, line) in text.lines().enumerate() {
            let lineno = index + 1;
            if line.trim().is_empty() {
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            let err = |what: &str| format!("line {lineno}: {what}");
            match fields.first().copied() {
                Some("thread") => {
                    if fields.len() != 7 {
                        return Err(err("thread record needs 7 fields"));
                    }
                    let parse = |i: usize, what: &str| -> Result<usize, String> {
                        fields[i]
                            .parse::<usize>()
                            .map_err(|_| err(&format!("bad {what}: {:?}", fields[i])))
                    };
                    let id = parse(1, "thread id")? as u64;
                    let start_line = parse(3, "start line")?;
                    let end_line = parse(4, "end line")?;
                    store.next_thread_id = store.next_thread_id.max(id + 1);
                    store.threads.push(CommentThread {
                        id,
                        file: unescape_field(fields[2]),
                        start_line: start_line.min(end_line),
                        end_line: start_line.max(end_line),
                        resolved: fields[5] == "1",
                        orphaned: fields[6] == "1",
                        comments: Vec::new(),
                    });
                }
                Some("comment") => {
                    if fields.len() != 6 {
                        return Err(err("comment record needs 6 fields"));
                    }
                    let thread_id: u64 = fields[1]
                        .parse()
                        .map_err(|_| err(&format!("bad thread id: {:?}", fields[1])))?;
                    let id: u64 = fields[2]
                        .parse()
                        .map_err(|_| err(&format!("bad comment id: {:?}", fields[2])))?;
                    let created_ms: u64 = fields[4]
                        .parse()
                        .map_err(|_| err(&format!("bad timestamp: {:?}", fields[4])))?;
                    store.next_comment_id = store.next_comment_id.max(id + 1);
                    let thread = store
                        .threads
                        .iter_mut()
                        .find(|t| t.id == thread_id)
                        .ok_or_else(|| {
                            err(&format!("comment for unknown thread {thread_id}"))
                        })?;
                    thread.comments.push(Comment {
                        id,
                        author: unescape_field(fields[3]),
                        body: unescape_field(fields[5]),
                        created_ms,
                    });
                }
                _ => return Err(err(&format!("unknown record: {:?}", fields[0]))),
            }
        }
        Ok(store)
    }

    /// Display rows for threads (optionally one file; resolved
    /// threads included only when asked), e.g.
    /// `▸ src/main.rs:12-14 · Alice: why is this async? (2 replies)`.
    /// Line numbers are rendered 1-based.
    pub fn render_rows(&self, file: Option<&str>, include_resolved: bool) -> Vec<String> {
        let mut threads: Vec<&CommentThread> = self
            .threads
            .iter()
            .filter(|t| file.map_or(true, |f| t.file == f))
            .filter(|t| include_resolved || !t.resolved)
            .collect();
        threads.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then_with(|| a.start_line.cmp(&b.start_line))
                .then_with(|| a.id.cmp(&b.id))
        });
        threads
            .into_iter()
            .map(|thread| {
                let marker = if thread.orphaned {
                    "⚠"
                } else if thread.resolved {
                    "✓"
                } else {
                    "▸"
                };
                let range = if thread.start_line == thread.end_line {
                    format!("{}", thread.start_line + 1)
                } else {
                    format!("{}-{}", thread.start_line + 1, thread.end_line + 1)
                };
                let author = thread
                    .comments
                    .first()
                    .map(|c| c.author.as_str())
                    .unwrap_or("?");
                let replies = thread.comments.len().saturating_sub(1);
                let mut row = format!(
                    "{marker} {}:{range} · {author}: {}",
                    thread.file,
                    thread.title()
                );
                if replies == 1 {
                    row.push_str(" (1 reply)");
                } else if replies > 1 {
                    row.push_str(&format!(" ({replies} replies)"));
                }
                if thread.orphaned {
                    row.push_str(" [anchored code deleted]");
                }
                row
            })
            .collect()
    }
}

/// Escape one persistence field. Inverse of [`unescape_field`].
fn escape_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(c),
        }
    }
    out
}

fn unescape_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                // Unknown escape: keep both characters verbatim so a
                // hand-edited file loses nothing.
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Combined collaboration panel rows: a presence section followed by
/// a threads section, ready for either surface to paint. `file`
/// scopes the thread list (and is named in its header) when given.
pub fn render_collab_panel(
    presence: &PresenceStore,
    threads: &ThreadStore,
    file: Option<&str>,
    now_ms: u64,
) -> Vec<String> {
    let mut rows = Vec::new();
    let alive = presence.alive(now_ms).len();
    rows.push(format!("Collaborators ({alive} online)"));
    let presence_rows = presence.render_rows(now_ms);
    if presence_rows.is_empty() {
        rows.push("  (nobody else here)".to_string());
    } else {
        rows.extend(presence_rows.into_iter().map(|r| format!("  {r}")));
    }
    let open = threads.open_count(file);
    match file {
        Some(f) => rows.push(format!("Comments on {f} ({open} open)")),
        None => rows.push(format!("Comments ({open} open)")),
    }
    let thread_rows = threads.render_rows(file, false);
    if thread_rows.is_empty() {
        rows.push("  (no open threads)".to_string());
    } else {
        rows.extend(thread_rows.into_iter().map(|r| format!("  {r}")));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_expiry_and_rows() {
        let mut store = PresenceStore::with_ttl(1_000);
        let mut alice = Peer::new("alice", "Alice Adams", 0);
        alice.file = Some("src/main.rs".to_string());
        alice.cursor = CursorPos::new(11, 3);
        alice.selection = Some(Selection::new(CursorPos::new(11, 0), CursorPos::new(13, 2)));
        store.upsert(alice);
        store.upsert(Peer::new("bob", "Bob", 0));
        assert_eq!(store.alive(500).len(), 2);
        assert!(store.heartbeat("alice", 900));
        assert!(!store.heartbeat("nobody", 900));
        // Bob's heartbeat is 1500ms old at t=1500: expired. Alice's is 600.
        assert_eq!(store.expire(1_500), vec!["bob".to_string()]);
        let rows = store.render_rows(1_500);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].contains("Alice Adams — src/main.rs:12:4"), "{rows:?}");
        assert!(rows[0].contains("3 lines selected"), "{rows:?}");
        assert_eq!(store.alive_in_file("src/main.rs", 1_500).len(), 1);
        assert_eq!(color_for_id("alice"), color_for_id("alice"));
        assert_eq!(Peer::new("x", "Alice Adams", 0).initials(), "AA");
    }

    #[test]
    fn apply_and_invert_round_trip() {
        let doc = "héllo world";
        let ins = TextOp::insert(5, " brave", "a");
        let after = apply_op(doc, &ins).unwrap();
        assert_eq!(after, "héllo brave world");
        assert_eq!(apply_op(&after, &invert_op(doc, &ins).unwrap()).unwrap(), doc);
        let del = TextOp::delete(0, 2, "a");
        let after = apply_op(doc, &del).unwrap();
        assert_eq!(apply_op(&after, &invert_op(doc, &del).unwrap()).unwrap(), doc);
        assert!(apply_op(doc, &TextOp::insert(999, "x", "a")).is_err());
        assert!(apply_op(doc, &TextOp::delete(10, 5, "a")).is_err());
    }

    fn assert_converges(doc: &str, a: &TextOp, b: &TextOp) {
        let (a_after_b, b_after_a) = transform_pair(a, b);
        let left = apply_ops(doc, &[a.clone(), b_after_a]).unwrap();
        let right = apply_ops(doc, &[b.clone(), a_after_b]).unwrap();
        assert_eq!(left, right, "a={a:?} b={b:?}");
    }

    #[test]
    fn transform_converges() {
        let doc = "abcdefghij";
        // Insert vs insert, same spot, different authors.
        assert_converges(doc, &TextOp::insert(3, "XX", "alice"), &TextOp::insert(3, "YY", "bob"));
        // Insert inside a concurrent delete (delete wins) and at its edges.
        assert_converges(doc, &TextOp::delete(2, 4, "alice"), &TextOp::insert(4, "ZZ", "bob"));
        assert_converges(doc, &TextOp::delete(2, 4, "alice"), &TextOp::insert(2, "ZZ", "bob"));
        assert_converges(doc, &TextOp::delete(2, 4, "alice"), &TextOp::insert(6, "ZZ", "bob"));
        // Overlapping deletes, and one delete swallowing the other.
        assert_converges(doc, &TextOp::delete(1, 5, "alice"), &TextOp::delete(4, 5, "bob"));
        assert_converges(doc, &TextOp::delete(2, 6, "alice"), &TextOp::delete(3, 2, "bob"));
        // Disjoint edits.
        assert_converges(doc, &TextOp::insert(0, ">", "alice"), &TextOp::delete(8, 2, "bob"));
        // Noop is identity under transform.
        assert_eq!(
            transform(&TextOp::noop("a"), &TextOp::insert(0, "x", "b")),
            TextOp::noop("a")
        );
    }

    #[test]
    fn compose_merges_sequential_ops() {
        // Typing "hello" char by char folds to one insert.
        let mut ops = vec![TextOp::insert(0, "h", "a")];
        for (i, c) in "ello".chars().enumerate() {
            ops = compose(&ops[0], &TextOp::insert(i + 1, c.to_string(), "a"));
            assert_eq!(ops.len(), 1);
        }
        assert_eq!(ops[0], TextOp::insert(0, "hello", "a"));
        // Insert then delete part of it.
        let ops = compose(&TextOp::insert(2, "hello", "a"), &TextOp::delete(3, 2, "a"));
        assert_eq!(ops, vec![TextOp::insert(2, "hlo", "a")]);
        // Insert then delete it entirely.
        let ops = compose(&TextOp::insert(2, "hi", "a"), &TextOp::delete(2, 2, "a"));
        assert!(ops[0].is_noop());
        // Forward deletes merge; different authors never merge.
        let ops = compose(&TextOp::delete(1, 2, "a"), &TextOp::delete(1, 3, "a"));
        assert_eq!(ops, vec![TextOp::delete(1, 5, "a")]);
        let ops = compose(&TextOp::insert(0, "x", "a"), &TextOp::insert(1, "y", "b"));
        assert_eq!(ops.len(), 2);
        // Composed form applies identically to the sequential pair.
        let doc = "0123456789";
        let first = TextOp::insert(3, "ABC", "a");
        let second = TextOp::delete(4, 1, "a");
        assert_eq!(
            apply_ops(doc, &[first.clone(), second.clone()]).unwrap(),
            apply_ops(doc, &compose(&first, &second)).unwrap()
        );
    }

    #[test]
    fn shift_offset_tracks_cursors() {
        let ins = TextOp::insert(5, "abc", "a");
        assert_eq!(shift_offset(4, &ins, false), 4);
        assert_eq!(shift_offset(5, &ins, false), 5);
        assert_eq!(shift_offset(5, &ins, true), 8);
        assert_eq!(shift_offset(9, &ins, false), 12);
        let del = TextOp::delete(5, 3, "a");
        assert_eq!(shift_offset(5, &del, false), 5);
        assert_eq!(shift_offset(7, &del, false), 5);
        assert_eq!(shift_offset(10, &del, false), 7);
    }

    #[test]
    fn threads_lifecycle_and_anchor_shifts() {
        let mut store = ThreadStore::new();
        let id = store.create("src/main.rs", 10, 12, "Alice", "why async?", 100);
        assert!(store.reply(id, "Bob", "because IO\tblocks\nreally", 200).is_some());
        assert!(store.reply(999, "Bob", "hi", 200).is_none());
        assert_eq!(store.open_count(Some("src/main.rs")), 1);
        // Insert 3 lines above: thread moves down intact.
        store.shift_for_insert("src/main.rs", 0, 3);
        let t = store.get(id).unwrap();
        assert_eq!((t.start_line, t.end_line), (13, 15));
        // Insert inside the range: range grows.
        store.shift_for_insert("src/main.rs", 14, 2);
        let t = store.get(id).unwrap();
        assert_eq!((t.start_line, t.end_line), (13, 17));
        // Delete 2 lines above: moves back up.
        store.shift_for_delete("src/main.rs", 0, 2);
        let t = store.get(id).unwrap();
        assert_eq!((t.start_line, t.end_line), (11, 15));
        // Delete overlapping the tail: shrinks to survivors.
        store.shift_for_delete("src/main.rs", 14, 5);
        let t = store.get(id).unwrap();
        assert_eq!((t.start_line, t.end_line), (11, 13));
        assert!(!t.orphaned);
        assert_eq!(store.threads_at_line("src/main.rs", 12).len(), 1);
        // Delete everything anchored: orphaned, kept for history.
        store.shift_for_delete("src/main.rs", 11, 3);
        let t = store.get(id).unwrap();
        assert!(t.orphaned);
        assert_eq!(store.open_count(None), 0);
        // Other files are untouched by shifts.
        let other = store.create("README.md", 0, 0, "Alice", "docs", 300);
        store.shift_for_insert("src/main.rs", 0, 10);
        assert_eq!(store.get(other).unwrap().start_line, 0);
        // Resolve/reopen/remove.
        assert!(store.set_resolved(other, true));
        assert_eq!(store.open_count(None), 0);
        assert!(store.set_resolved(other, false));
        assert!(store.remove(other));
        assert!(!store.remove(other));
    }

    #[test]
    fn thread_persistence_round_trip() {
        let mut store = ThreadStore::new();
        let id = store.create("src/weird\tname.rs", 4, 6, "Al\\ice", "line1\nline2", 42);
        store.reply(id, "Bob", "agreed", 43);
        store.set_resolved(id, true);
        let text = store.to_lines();
        let loaded = ThreadStore::from_lines(&text).unwrap();
        assert_eq!(loaded, store);
        // New ids after load do not collide with loaded ones.
        let mut loaded = loaded;
        let new_id = loaded.create("a.rs", 0, 0, "C", "hi", 50);
        assert_ne!(new_id, id);
        // Malformed input errors instead of dropping data.
        assert!(ThreadStore::from_lines("bogus\t1\n").is_err());
        assert!(ThreadStore::from_lines("comment\t9\t1\tA\t0\thi\n").is_err());
        assert!(ThreadStore::from_lines("thread\tx\tf\t0\t0\t0\t0\n").is_err());
    }

    #[test]
    fn panel_rows_combine_presence_and_threads() {
        let mut presence = PresenceStore::new();
        presence.upsert(Peer::new("alice", "Alice", 0));
        let mut threads = ThreadStore::new();
        threads.create("src/main.rs", 0, 0, "Alice", "look here", 0);
        let rows = render_collab_panel(&presence, &threads, Some("src/main.rs"), 10);
        assert!(rows[0].contains("1 online"), "{rows:?}");
        assert!(rows.iter().any(|r| r.contains("1 open")), "{rows:?}");
        assert!(rows.iter().any(|r| r.contains("look here")), "{rows:?}");
    }
}
