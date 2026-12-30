//! AV-75 — Selection Algebra.
//!
//! Multi-cursor editing grows powerful when selections compose like
//! sets: union this column with that word, intersect the matches with
//! the visible region, subtract the already-edited ranges. This core is
//! that algebra over half-open character ranges `[start, end)`: every
//! operation normalises (sort, drop empties, merge overlaps and
//! adjacencies) so results are canonical and comparable. Pure interval
//! maths — the editor applies the results to its selections.
//!
//! This is **not** snippet expansion (AV-47) or macros (AV-41): those
//! produce text and commands; this composes where the cursors are.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CharRange {
    pub start: usize,
    pub end: usize,
}

impl CharRange {
    /// Normalising constructor: endpoints swap if reversed.
    pub fn new(start: usize, end: usize) -> Self {
        if start <= end {
            Self { start, end }
        } else {
            Self {
                start: end,
                end: start,
            }
        }
    }

    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    pub fn is_empty(&self) -> bool {
        self.start >= self.end
    }

    pub fn contains(&self, index: usize) -> bool {
        index >= self.start && index < self.end
    }
}

/// Canonical form: sorted, non-empty, non-overlapping ranges with
/// adjacent ranges merged.
pub fn normalize(mut ranges: Vec<CharRange>) -> Vec<CharRange> {
    ranges.retain(|r| !r.is_empty());
    ranges.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.end.cmp(&b.end)));
    let mut out: Vec<CharRange> = Vec::new();
    for range in ranges {
        match out.last_mut() {
            Some(last) if range.start <= last.end => {
                last.end = last.end.max(range.end);
            }
            _ => out.push(range),
        }
    }
    out
}

/// Set union of two range lists.
pub fn union(a: &[CharRange], b: &[CharRange]) -> Vec<CharRange> {
    let mut all: Vec<CharRange> = a.to_vec();
    all.extend(b.iter().copied());
    normalize(all)
}

/// Set intersection of two range lists.
pub fn intersect(a: &[CharRange], b: &[CharRange]) -> Vec<CharRange> {
    let a = normalize(a.to_vec());
    let b = normalize(b.to_vec());
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let start = a[i].start.max(b[j].start);
        let end = a[i].end.min(b[j].end);
        if start < end {
            out.push(CharRange { start, end });
        }
        if a[i].end <= b[j].end {
            i += 1;
        } else {
            j += 1;
        }
    }
    normalize(out)
}

/// Set difference `a - b`: parts of `a` not covered by `b`.
pub fn subtract(a: &[CharRange], b: &[CharRange]) -> Vec<CharRange> {
    let a = normalize(a.to_vec());
    let b = normalize(b.to_vec());
    let mut out = Vec::new();
    let mut j = 0;
    for range in &a {
        let mut cursor = range.start;
        while j < b.len() && b[j].end <= cursor {
            j += 1;
        }
        let mut k = j;
        while k < b.len() && b[k].start < range.end {
            if b[k].start > cursor {
                out.push(CharRange {
                    start: cursor,
                    end: b[k].start.min(range.end),
                });
            }
            cursor = cursor.max(b[k].end);
            if cursor >= range.end {
                break;
            }
            k += 1;
        }
        if cursor < range.end {
            out.push(CharRange {
                start: cursor,
                end: range.end,
            });
        }
    }
    normalize(out)
}

/// Everything in `[0, len)` not covered by `ranges`.
pub fn complement(ranges: &[CharRange], len: usize) -> Vec<CharRange> {
    subtract(&[CharRange::new(0, len)], ranges)
}

/// Total covered characters.
pub fn covered_len(ranges: &[CharRange]) -> usize {
    normalize(ranges.to_vec()).iter().map(|r| r.len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(start: usize, end: usize) -> CharRange {
        CharRange::new(start, end)
    }

    #[test]
    fn normalize_merges_overlaps_and_adjacencies() {
        let out = normalize(vec![r(5, 9), r(0, 3), r(3, 5), r(20, 20), r(9, 12)]);
        assert_eq!(out, vec![r(0, 12)]);
        assert_eq!(covered_len(&[r(0, 3), r(2, 5)]), 5);
    }

    #[test]
    fn intersect_keeps_only_shared_parts() {
        let out = intersect(&[r(0, 10), r(20, 30)], &[r(5, 25)]);
        assert_eq!(out, vec![r(5, 10), r(20, 25)]);
        assert!(intersect(&[r(0, 2)], &[r(5, 9)]).is_empty());
    }

    #[test]
    fn subtract_can_split_a_range_in_two() {
        let out = subtract(&[r(0, 20)], &[r(5, 8), r(12, 30)]);
        assert_eq!(out, vec![r(0, 5), r(8, 12)]);
    }

    #[test]
    fn complement_fills_the_gaps_to_len() {
        let out = complement(&[r(2, 4), r(6, 7)], 9);
        assert_eq!(out, vec![r(0, 2), r(4, 6), r(7, 9)]);
        assert!(complement(&[r(0, 9)], 9).is_empty());
    }

    #[test]
    fn reversed_endpoints_normalise() {
        assert_eq!(CharRange::new(9, 4), r(4, 9));
        assert!(r(4, 9).contains(4));
        assert!(!r(4, 9).contains(9));
    }
}
