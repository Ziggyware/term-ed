//! Split layout engine (shared core): a binary-tree model of editor panes.
//!
//! One [`SplitLayout`] drives both surfaces: the TUI maps each group's
//! [`Rect`] onto terminal cells and the desktop UI maps the same rects onto
//! its window grid, so splitting, closing, focusing, resizing, and
//! equalizing behave identically everywhere and a saved layout restores the
//! same arrangement in either surface.
//!
//! Each leaf holds a *group* id (an editor group / tab strip). Group ids are
//! allocated monotonically and never reused within a layout, even across
//! close + serialize + deserialize, so surfaces can key per-group state
//! (open tabs, scroll, focus) by id safely.

/// Direction of a split. `Vertical` places panes side by side in columns
/// (a vertical divider); `Horizontal` stacks them in rows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SplitDirection {
    Vertical,
    Horizontal,
}

/// An axis-aligned rectangle in cell units (terminal cells in the TUI,
/// grid cells on the desktop).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

/// One node of the layout tree: either a leaf editor group or a split of
/// the available space between two subtrees. `ratio` is the fraction of
/// the split's extent given to `first` (before the divider gap).
#[derive(Clone, Debug)]
pub enum LayoutNode {
    Leaf {
        group: usize,
    },
    Split {
        dir: SplitDirection,
        ratio: f32,
        first: Box<LayoutNode>,
        second: Box<LayoutNode>,
    },
}

impl LayoutNode {
    fn leaf_count(&self) -> usize {
        match self {
            LayoutNode::Leaf { .. } => 1,
            LayoutNode::Split { first, second, .. } => first.leaf_count() + second.leaf_count(),
        }
    }

    fn contains(&self, group: usize) -> bool {
        match self {
            LayoutNode::Leaf { group: g } => *g == group,
            LayoutNode::Split { first, second, .. } => {
                first.contains(group) || second.contains(group)
            }
        }
    }

    fn collect_groups(&self, out: &mut Vec<usize>) {
        match self {
            LayoutNode::Leaf { group } => out.push(*group),
            LayoutNode::Split { first, second, .. } => {
                first.collect_groups(out);
                second.collect_groups(out);
            }
        }
    }

    fn first_group(&self) -> usize {
        match self {
            LayoutNode::Leaf { group } => *group,
            LayoutNode::Split { first, .. } => first.first_group(),
        }
    }

    /// Replace the leaf holding `target` with `replacement`. Returns false
    /// if no such leaf exists.
    fn replace_leaf(&mut self, target: usize, replacement: LayoutNode) -> bool {
        match self {
            LayoutNode::Leaf { group } if *group == target => {
                *self = replacement;
                true
            }
            LayoutNode::Leaf { .. } => false,
            LayoutNode::Split { first, second, .. } => {
                first.replace_leaf(target, replacement.clone())
                    || second.replace_leaf(target, replacement)
            }
        }
    }

    /// Remove the leaf holding `target`, promoting its sibling subtree into
    /// the parent split's place. Returns false if the leaf is not found or
    /// is the root itself (nothing to promote).
    fn remove_leaf(&mut self, target: usize) -> bool {
        let LayoutNode::Split { first, second, .. } = self else {
            return false;
        };
        if matches!(**first, LayoutNode::Leaf { group } if group == target) {
            *self = (**second).clone();
            return true;
        }
        if matches!(**second, LayoutNode::Leaf { group } if group == target) {
            *self = (**first).clone();
            return true;
        }
        first.remove_leaf(target) || second.remove_leaf(target)
    }

    /// First group of the sibling subtree of the leaf holding `target`.
    fn sibling_first_group(&self, target: usize) -> Option<usize> {
        let LayoutNode::Split { first, second, .. } = self else {
            return None;
        };
        if matches!(**first, LayoutNode::Leaf { group } if group == target) {
            return Some(second.first_group());
        }
        if matches!(**second, LayoutNode::Leaf { group } if group == target) {
            return Some(first.first_group());
        }
        first
            .sibling_first_group(target)
            .or_else(|| second.sibling_first_group(target))
    }

    /// Adjust the deepest (nearest-ancestor) split containing `target`.
    /// Positive `delta` grows the pane holding `target`, whichever side of
    /// the split it is on. Returns false if no split contains it.
    fn resize_nearest(&mut self, target: usize, delta: f32) -> bool {
        let LayoutNode::Split {
            ratio,
            first,
            second,
            ..
        } = self
        else {
            return false;
        };
        if first.contains(target) {
            if first.resize_nearest(target, delta) {
                return true;
            }
            *ratio = (*ratio + delta).clamp(0.1, 0.9);
            true
        } else if second.contains(target) {
            if second.resize_nearest(target, delta) {
                return true;
            }
            *ratio = (*ratio - delta).clamp(0.1, 0.9);
            true
        } else {
            false
        }
    }

    fn equalize(&mut self) {
        if let LayoutNode::Split {
            ratio,
            first,
            second,
            ..
        } = self
        {
            let total = first.leaf_count() + second.leaf_count();
            *ratio = first.leaf_count() as f32 / total as f32;
            first.equalize();
            second.equalize();
        }
    }

    fn rects(&self, area: Rect, out: &mut Vec<(usize, Rect)>) {
        match self {
            LayoutNode::Leaf { group } => out.push((*group, area)),
            LayoutNode::Split {
                dir,
                ratio,
                first,
                second,
            } => {
                let ratio = ratio.clamp(0.05, 0.95);
                match dir {
                    SplitDirection::Vertical => {
                        // 1-cell divider gap when there is room for both
                        // panes plus the divider.
                        let gap: u16 = if area.w >= 3 { 1 } else { 0 };
                        let usable = area.w.saturating_sub(gap);
                        let mut first_w = (usable as f32 * ratio).round() as u16;
                        if usable >= 2 {
                            first_w = first_w.clamp(1, usable - 1);
                        } else {
                            first_w = usable;
                        }
                        let second_w = usable.saturating_sub(first_w);
                        first.rects(Rect { w: first_w, ..area }, out);
                        second.rects(
                            Rect {
                                x: area.x.saturating_add(first_w).saturating_add(gap),
                                w: second_w,
                                ..area
                            },
                            out,
                        );
                    }
                    SplitDirection::Horizontal => {
                        let gap: u16 = if area.h >= 3 { 1 } else { 0 };
                        let usable = area.h.saturating_sub(gap);
                        let mut first_h = (usable as f32 * ratio).round() as u16;
                        if usable >= 2 {
                            first_h = first_h.clamp(1, usable - 1);
                        } else {
                            first_h = usable;
                        }
                        let second_h = usable.saturating_sub(first_h);
                        first.rects(Rect { h: first_h, ..area }, out);
                        second.rects(
                            Rect {
                                y: area.y.saturating_add(first_h).saturating_add(gap),
                                h: second_h,
                                ..area
                            },
                            out,
                        );
                    }
                }
            }
        }
    }

    fn to_json(&self) -> serde_json::Value {
        match self {
            LayoutNode::Leaf { group } => serde_json::json!({ "leaf": group }),
            LayoutNode::Split {
                dir,
                ratio,
                first,
                second,
            } => serde_json::json!({
                "split": {
                    "dir": match dir {
                        SplitDirection::Vertical => "vertical",
                        SplitDirection::Horizontal => "horizontal",
                    },
                    "ratio": ratio,
                    "first": first.to_json(),
                    "second": second.to_json(),
                }
            }),
        }
    }

    fn from_json(value: &serde_json::Value) -> Result<LayoutNode, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "invalid layout: node is not an object".to_string())?;
        if let Some(leaf) = obj.get("leaf") {
            let group = leaf.as_u64().ok_or_else(|| {
                "invalid layout: 'leaf' must be a non-negative integer".to_string()
            })? as usize;
            return Ok(LayoutNode::Leaf { group });
        }
        if let Some(split) = obj.get("split") {
            let split = split
                .as_object()
                .ok_or_else(|| "invalid layout: 'split' must be an object".to_string())?;
            let dir = match split.get("dir").and_then(|v| v.as_str()) {
                Some("vertical") => SplitDirection::Vertical,
                Some("horizontal") => SplitDirection::Horizontal,
                _ => {
                    return Err(
                        "invalid layout: split 'dir' must be \"vertical\" or \"horizontal\""
                            .to_string(),
                    );
                }
            };
            let ratio = split
                .get("ratio")
                .and_then(|v| v.as_f64())
                .filter(|r| r.is_finite())
                .ok_or_else(|| "invalid layout: split 'ratio' must be a number".to_string())?
                as f32;
            let first = split
                .get("first")
                .ok_or_else(|| "invalid layout: split is missing 'first'".to_string())?;
            let second = split
                .get("second")
                .ok_or_else(|| "invalid layout: split is missing 'second'".to_string())?;
            return Ok(LayoutNode::Split {
                dir,
                ratio: ratio.clamp(0.1, 0.9),
                first: Box::new(LayoutNode::from_json(first)?),
                second: Box::new(LayoutNode::from_json(second)?),
            });
        }
        Err("invalid layout: node has neither 'leaf' nor 'split'".to_string())
    }
}

/// A complete split layout: the pane tree plus which group is active.
///
/// The default layout is a single leaf, group 0, active.
#[derive(Clone, Debug)]
pub struct SplitLayout {
    pub root: LayoutNode,
    pub active_group: usize,
    next_group: usize,
}

impl Default for SplitLayout {
    fn default() -> Self {
        SplitLayout {
            root: LayoutNode::Leaf { group: 0 },
            active_group: 0,
            next_group: 1,
        }
    }
}

impl SplitLayout {
    /// Split the active pane in `dir` at a 0.5 ratio. The existing group
    /// keeps the first (left/top) side; the new group takes the second
    /// side and becomes active. Returns the new group id.
    pub fn split_active(&mut self, dir: SplitDirection) -> usize {
        let new_group = self.next_group;
        self.next_group += 1;
        let replacement = LayoutNode::Split {
            dir,
            ratio: 0.5,
            first: Box::new(LayoutNode::Leaf {
                group: self.active_group,
            }),
            second: Box::new(LayoutNode::Leaf { group: new_group }),
        };
        // The active group is always a leaf in the tree, so this succeeds;
        // if state were somehow inconsistent, fall back to a fresh split
        // over the whole tree rather than losing panes.
        if !self
            .root
            .replace_leaf(self.active_group, replacement.clone())
        {
            let old = std::mem::replace(&mut self.root, LayoutNode::Leaf { group: new_group });
            self.root = LayoutNode::Split {
                dir,
                ratio: 0.5,
                first: Box::new(old),
                second: Box::new(LayoutNode::Leaf { group: new_group }),
            };
        }
        self.active_group = new_group;
        new_group
    }

    /// Close the active pane, promoting its sibling subtree into its place.
    /// Focus moves to the sibling's first group. Returns `false` (and
    /// changes nothing) when only one group remains.
    pub fn close_active(&mut self) -> bool {
        if self.group_count() <= 1 {
            return false;
        }
        let closing = self.active_group;
        let sibling = self.root.sibling_first_group(closing);
        if !self.root.remove_leaf(closing) {
            return false;
        }
        self.active_group = sibling.unwrap_or_else(|| self.root.first_group());
        true
    }

    /// Move focus to the next group in in-order traversal, wrapping around.
    /// Returns the newly active group id.
    pub fn focus_next(&mut self) -> usize {
        let groups = self.groups();
        if let Some(i) = groups.iter().position(|g| *g == self.active_group) {
            self.active_group = groups[(i + 1) % groups.len()];
        }
        self.active_group
    }

    /// Move focus to the previous group in in-order traversal, wrapping
    /// around. Returns the newly active group id.
    pub fn focus_prev(&mut self) -> usize {
        let groups = self.groups();
        if let Some(i) = groups.iter().position(|g| *g == self.active_group) {
            self.active_group = groups[(i + groups.len() - 1) % groups.len()];
        }
        self.active_group
    }

    /// Focus `group` directly. Returns `false` if no such group exists.
    pub fn focus_group(&mut self, group: usize) -> bool {
        if self.root.contains(group) {
            self.active_group = group;
            true
        } else {
            false
        }
    }

    /// Resize the active pane by `delta` (fraction of its parent split):
    /// positive grows it, negative shrinks it. Adjusts the nearest ancestor
    /// split's ratio, clamped to 0.1..=0.9. No-op for a single pane.
    pub fn resize_active(&mut self, delta: f32) {
        if delta.is_finite() {
            self.root.resize_nearest(self.active_group, delta);
        }
    }

    /// Set every split's ratio proportionally to its leaf counts, so all
    /// panes end up the same size along each split axis.
    pub fn equalize(&mut self) {
        self.root.equalize();
    }

    /// All group ids in in-order (left-to-right / top-to-bottom) traversal.
    pub fn groups(&self) -> Vec<usize> {
        let mut out = Vec::new();
        self.root.collect_groups(&mut out);
        out
    }

    /// Number of panes (leaf groups).
    pub fn group_count(&self) -> usize {
        self.root.leaf_count()
    }

    /// The rectangle for every group within `area`, in in-order traversal.
    /// Adjacent panes are separated by a 1-cell divider gap when the area
    /// is large enough to afford it.
    pub fn rects(&self, area: Rect) -> Vec<(usize, Rect)> {
        let mut out = Vec::with_capacity(self.group_count());
        self.root.rects(area, &mut out);
        out
    }

    /// Serialize the layout (tree, ratios, active group, and the next group
    /// id so ids are never reused after a restore) to JSON.
    pub fn serialize(&self) -> String {
        serde_json::json!({
            "active": self.active_group,
            "next": self.next_group,
            "root": self.root.to_json(),
        })
        .to_string()
    }

    /// Parse a layout previously produced by [`SplitLayout::serialize`].
    /// Rejects duplicate group ids and an active group that does not exist.
    pub fn deserialize(text: &str) -> Result<SplitLayout, String> {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("invalid layout JSON: {e}"))?;
        let obj = value
            .as_object()
            .ok_or_else(|| "invalid layout: expected a JSON object".to_string())?;
        let root_value = obj
            .get("root")
            .ok_or_else(|| "invalid layout: missing 'root'".to_string())?;
        let root = LayoutNode::from_json(root_value)?;

        let mut groups = Vec::new();
        root.collect_groups(&mut groups);
        let mut sorted = groups.clone();
        sorted.sort_unstable();
        if sorted.windows(2).any(|w| w[0] == w[1]) {
            return Err("invalid layout: duplicate group id".to_string());
        }
        let max_group = sorted.last().copied().unwrap_or(0);

        let active_group = match obj.get("active") {
            Some(v) => v.as_u64().ok_or_else(|| {
                "invalid layout: 'active' must be a non-negative integer".to_string()
            })? as usize,
            None => root.first_group(),
        };
        if !groups.contains(&active_group) {
            return Err(format!(
                "invalid layout: active group {active_group} does not exist"
            ));
        }
        let next_group = match obj.get("next") {
            Some(v) => {
                let n = v.as_u64().ok_or_else(|| {
                    "invalid layout: 'next' must be a non-negative integer".to_string()
                })? as usize;
                // Never hand out an id that is already in the tree.
                n.max(max_group + 1)
            }
            None => max_group + 1,
        };
        Ok(SplitLayout {
            root,
            active_group,
            next_group,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(w: u16, h: u16) -> Rect {
        Rect { x: 0, y: 0, w, h }
    }

    #[test]
    fn default_is_single_active_group_zero() {
        let layout = SplitLayout::default();
        assert_eq!(layout.groups(), vec![0]);
        assert_eq!(layout.group_count(), 1);
        assert_eq!(layout.active_group, 0);
        assert_eq!(layout.rects(area(80, 24)), vec![(0, area(80, 24))]);
    }

    #[test]
    fn split_active_creates_and_focuses_new_group() {
        let mut layout = SplitLayout::default();
        let g = layout.split_active(SplitDirection::Vertical);
        assert_eq!(g, 1);
        assert_eq!(layout.active_group, 1);
        assert_eq!(layout.groups(), vec![0, 1]);
        let g2 = layout.split_active(SplitDirection::Horizontal);
        assert_eq!(g2, 2);
        assert_eq!(layout.groups(), vec![0, 1, 2]);
        assert_eq!(layout.group_count(), 3);
    }

    #[test]
    fn split_of_non_active_side_keeps_in_order() {
        let mut layout = SplitLayout::default();
        layout.split_active(SplitDirection::Vertical); // [0 | 1], active 1
        assert!(layout.focus_group(0));
        let g = layout.split_active(SplitDirection::Horizontal);
        assert_eq!(layout.groups(), vec![0, g, 1]);
        assert_eq!(layout.active_group, g);
    }

    #[test]
    fn close_active_promotes_sibling_and_moves_focus() {
        let mut layout = SplitLayout::default();
        layout.split_active(SplitDirection::Vertical); // active 1
        assert!(layout.close_active());
        assert_eq!(layout.groups(), vec![0]);
        assert_eq!(layout.active_group, 0);
    }

    #[test]
    fn close_only_pane_is_refused() {
        let mut layout = SplitLayout::default();
        assert!(!layout.close_active());
        assert_eq!(layout.groups(), vec![0]);
        assert_eq!(layout.active_group, 0);
    }

    #[test]
    fn close_nested_pane_promotes_sibling_subtree() {
        let mut layout = SplitLayout::default();
        layout.split_active(SplitDirection::Vertical); // [0 | 1]
        layout.split_active(SplitDirection::Horizontal); // [0 | [1 / 2]], active 2
        assert!(layout.close_active()); // closes 2, 1 promoted
        assert_eq!(layout.groups(), vec![0, 1]);
        assert_eq!(layout.active_group, 1);
        assert!(layout.close_active());
        assert_eq!(layout.groups(), vec![0]);
    }

    #[test]
    fn focus_next_and_prev_wrap() {
        let mut layout = SplitLayout::default();
        layout.split_active(SplitDirection::Vertical);
        layout.split_active(SplitDirection::Vertical);
        assert_eq!(layout.active_group, 2);
        assert_eq!(layout.focus_next(), 0);
        assert_eq!(layout.focus_next(), 1);
        assert_eq!(layout.focus_prev(), 0);
        assert_eq!(layout.focus_prev(), 2);
    }

    #[test]
    fn focus_group_rejects_unknown() {
        let mut layout = SplitLayout::default();
        layout.split_active(SplitDirection::Vertical);
        assert!(layout.focus_group(0));
        assert_eq!(layout.active_group, 0);
        assert!(!layout.focus_group(99));
        assert_eq!(layout.active_group, 0);
    }

    #[test]
    fn resize_grows_active_and_clamps() {
        let mut layout = SplitLayout::default();
        layout.split_active(SplitDirection::Vertical); // active 1 (second side)
        let before = layout.rects(area(101, 10));
        layout.resize_active(0.2); // grow second pane: ratio 0.5 -> 0.3
        let after = layout.rects(area(101, 10));
        assert!(after[1].1.w > before[1].1.w);
        layout.resize_active(10.0); // clamp ratio at 0.1
        let clamped = layout.rects(area(101, 10));
        assert_eq!(clamped[0].1.w, 10); // usable 100 * 0.1
        layout.resize_active(-10.0); // clamp ratio at 0.9
        let clamped = layout.rects(area(101, 10));
        assert_eq!(clamped[0].1.w, 90);
    }

    #[test]
    fn resize_adjusts_nearest_ancestor_only() {
        let mut layout = SplitLayout::default();
        layout.split_active(SplitDirection::Vertical); // outer [0 | 1]
        layout.split_active(SplitDirection::Horizontal); // [0 | [1 / 2]], active 2
        let before = layout.rects(area(101, 41));
        layout.resize_active(0.1); // inner split only
        let after = layout.rects(area(101, 41));
        assert_eq!(before[0].1, after[0].1, "outer split untouched");
        assert!(after[2].1.h > before[2].1.h);
    }

    #[test]
    fn resize_single_pane_is_noop() {
        let mut layout = SplitLayout::default();
        layout.resize_active(0.3);
        assert_eq!(layout.rects(area(80, 24)), vec![(0, area(80, 24))]);
    }

    #[test]
    fn equalize_makes_panes_even_by_leaf_count() {
        let mut layout = SplitLayout::default();
        layout.split_active(SplitDirection::Vertical);
        layout.split_active(SplitDirection::Vertical); // [0 | [1 | 2]]
        layout.resize_active(-0.4);
        layout.equalize();
        // Outer ratio 1/3, inner 1/2: all three columns ~equal.
        let rects = layout.rects(area(302, 10));
        let widths: Vec<u16> = rects.iter().map(|(_, r)| r.w).collect();
        assert_eq!(widths, vec![100, 100, 100]);
    }

    #[test]
    fn rects_vertical_has_one_cell_divider() {
        let mut layout = SplitLayout::default();
        layout.split_active(SplitDirection::Vertical);
        let rects = layout.rects(Rect {
            x: 5,
            y: 2,
            w: 101,
            h: 20,
        });
        assert_eq!(
            rects[0],
            (
                0,
                Rect {
                    x: 5,
                    y: 2,
                    w: 50,
                    h: 20
                }
            )
        );
        assert_eq!(
            rects[1],
            (
                1,
                Rect {
                    x: 56,
                    y: 2,
                    w: 50,
                    h: 20
                }
            )
        );
    }

    #[test]
    fn rects_horizontal_stacks_with_divider() {
        let mut layout = SplitLayout::default();
        layout.split_active(SplitDirection::Horizontal);
        let rects = layout.rects(area(80, 41));
        assert_eq!(rects[0].1, area(80, 20));
        assert_eq!(
            rects[1].1,
            Rect {
                x: 0,
                y: 21,
                w: 80,
                h: 20
            }
        );
    }

    #[test]
    fn rects_tiny_area_still_covers_every_group() {
        let mut layout = SplitLayout::default();
        layout.split_active(SplitDirection::Vertical);
        layout.split_active(SplitDirection::Horizontal);
        for (w, h) in [(0, 0), (1, 1), (2, 2), (3, 1)] {
            let rects = layout.rects(area(w, h));
            assert_eq!(rects.len(), 3, "area {w}x{h}");
            let ids: Vec<usize> = rects.iter().map(|(g, _)| *g).collect();
            assert_eq!(ids, vec![0, 1, 2]);
        }
    }

    #[test]
    fn serialize_round_trips_tree_ratios_and_active() {
        let mut layout = SplitLayout::default();
        layout.split_active(SplitDirection::Vertical);
        layout.split_active(SplitDirection::Horizontal);
        layout.resize_active(0.15);
        assert!(layout.focus_group(0));
        let text = layout.serialize();
        let back = SplitLayout::deserialize(&text).expect("round-trip parses");
        assert_eq!(back.groups(), layout.groups());
        assert_eq!(back.active_group, 0);
        assert_eq!(back.rects(area(101, 41)), layout.rects(area(101, 41)));
        assert_eq!(back.serialize(), text);
    }

    #[test]
    fn group_ids_never_reused_after_close_and_restore() {
        let mut layout = SplitLayout::default();
        layout.split_active(SplitDirection::Vertical); // group 1
        assert!(layout.close_active()); // group 1 gone
        let mut back = SplitLayout::deserialize(&layout.serialize()).unwrap();
        let g = back.split_active(SplitDirection::Vertical);
        assert_eq!(g, 2, "closed group id must not be recycled");
    }

    #[test]
    fn deserialize_rejects_invalid_layouts() {
        assert!(SplitLayout::deserialize("nope").is_err());
        assert!(SplitLayout::deserialize("{}").is_err());
        // Duplicate group ids.
        let dup = r#"{"active":0,"root":{"split":{"dir":"vertical","ratio":0.5,
            "first":{"leaf":0},"second":{"leaf":0}}}}"#;
        assert!(SplitLayout::deserialize(dup).is_err());
        // Active group that does not exist.
        let bad_active = r#"{"active":9,"root":{"leaf":0}}"#;
        assert!(SplitLayout::deserialize(bad_active).is_err());
        // Unknown direction.
        let bad_dir = r#"{"active":0,"root":{"split":{"dir":"diagonal","ratio":0.5,
            "first":{"leaf":0},"second":{"leaf":1}}}}"#;
        assert!(SplitLayout::deserialize(bad_dir).is_err());
    }

    #[test]
    fn deserialize_defaults_active_and_next() {
        let layout = SplitLayout::deserialize(r#"{"root":{"leaf":4}}"#).unwrap();
        assert_eq!(layout.active_group, 4);
        let mut layout = layout;
        assert_eq!(layout.split_active(SplitDirection::Vertical), 5);
    }
}
