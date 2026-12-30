//! AV-43 — Stroke Command Pad ($1-style gesture recognition).
//!
//! Touch and trackpad users think in strokes: a rightward flick to
//! advance, a circled word to look it up, a Z to undo. This module
//! recognises drawn strokes against user-defined templates with a
//! $1-style recipe — translation removed, uniform scaling to the
//! unit square, equidistant resampling to a fixed point count, then
//! mean-distance matching. Unlike the classic rotation-invariant
//! $1, orientation and traversal direction are deliberately
//! preserved: a rightward flick and a leftward flick are different
//! commands, not the same line. Stroke size, position and drawing
//! speed wash out in normalisation; the shape and its direction
//! remain. Templates are the user's own: draw a glyph once per
//! command and the pad learns it, entirely on-device.
//!
//! This is **not** dwell-to-invoke (AV-20, rest-timing inference):
//! strokes are deliberate drawings matched geometrically. (Sticky
//! modifiers for touch already exist in `app::StickyMods`;
//! gestures complement them.)

pub type Pt = (f32, f32);

#[derive(Clone, Debug, PartialEq)]
pub struct StrokeTemplate {
    pub name: String,
    pub points: Vec<Pt>,
}

impl StrokeTemplate {
    pub fn new(name: impl Into<String>, points: Vec<Pt>) -> Self {
        Self {
            name: name.into(),
            points,
        }
    }
}

pub const RESAMPLE_POINTS: usize = 16;
/// Mean normalised distance above which a stroke matches nothing.
pub const MAX_MATCH_DISTANCE: f32 = 0.45;

fn distance(a: Pt, b: Pt) -> f32 {
    ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
}

fn lerp(a: Pt, b: Pt, t: f32) -> Pt {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

/// Resample a polyline to `n` points at equal arc-length intervals,
/// preserving the first point, the last point and the direction of
/// travel.
fn resample(points: &[Pt], n: usize) -> Vec<Pt> {
    if points.is_empty() || n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![points[0]];
    }
    let total: f32 = points.windows(2).map(|w| distance(w[0], w[1])).sum();
    if total == 0.0 {
        return vec![points[0]; n];
    }
    let step = total / (n - 1) as f32;
    let mut out: Vec<Pt> = Vec::with_capacity(n);
    out.push(points[0]);
    let mut seg_index = 1usize;
    let mut seg_start = points[0];
    let mut seg_start_dist = 0.0f32;
    while out.len() < n {
        let target = step * out.len() as f32;
        let mut placed = false;
        while seg_index < points.len() {
            let seg_end = points[seg_index];
            let seg_len = distance(seg_start, seg_end);
            let seg_end_dist = seg_start_dist + seg_len;
            if target <= seg_end_dist {
                let t = if seg_len == 0.0 {
                    0.0
                } else {
                    (target - seg_start_dist) / seg_len
                };
                out.push(lerp(seg_start, seg_end, t));
                placed = true;
                break;
            }
            seg_start = seg_end;
            seg_start_dist = seg_end_dist;
            seg_index += 1;
        }
        if !placed {
            // Floating-point drift at the final target: land exactly
            // on the last point.
            out.push(*points.last().unwrap());
        }
    }
    out
}

/// Canonical form: translate the bounding box to the origin, scale
/// it uniformly into the unit square, and resample to
/// [`RESAMPLE_POINTS`] equidistant points. Orientation and
/// traversal direction are preserved on purpose (see module docs).
pub fn normalize(points: &[Pt]) -> Vec<Pt> {
    if points.is_empty() {
        return Vec::new();
    }
    let min_x = points.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let max_x = points.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
    let min_y = points.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let max_y = points.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
    let size = (max_x - min_x).max(max_y - min_y).max(f32::MIN_POSITIVE);
    let scaled: Vec<Pt> = points
        .iter()
        .map(|(x, y)| ((x - min_x) / size, (y - min_y) / size))
        .collect();
    resample(&scaled, RESAMPLE_POINTS)
}

fn mean_distance(a: &[Pt], b: &[Pt]) -> f32 {
    let n = a.len().min(b.len());
    if n == 0 {
        return f32::INFINITY;
    }
    let total: f32 = a[..n]
        .iter()
        .zip(b[..n].iter())
        .map(|(p, q)| ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt())
        .sum();
    total / n as f32
}

/// Recognise `points` against `templates`. Returns the best-matching
/// template name and its mean distance, or `None` if every template
/// is farther than [`MAX_MATCH_DISTANCE`] (or inputs are empty).
pub fn recognize(points: &[Pt], templates: &[StrokeTemplate]) -> Option<(String, f32)> {
    if points.len() < 2 || templates.is_empty() {
        return None;
    }
    let candidate = normalize(points);
    let mut best: Option<(String, f32)> = None;
    for template in templates {
        if template.points.len() < 2 {
            continue;
        }
        let reference = normalize(&template.points);
        let distance = mean_distance(&candidate, &reference);
        let better = match &best {
            None => true,
            Some((_, best_distance)) => distance < *best_distance,
        };
        if better {
            best = Some((template.name.clone(), distance));
        }
    }
    best.filter(|(_, distance)| *distance <= MAX_MATCH_DISTANCE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_right() -> Vec<Pt> {
        (0..10).map(|i| (i as f32 * 10.0, 0.0)).collect()
    }

    fn line_left() -> Vec<Pt> {
        (0..10).map(|i| (90.0 - i as f32 * 10.0, 0.0)).collect()
    }

    fn circle() -> Vec<Pt> {
        (0..24)
            .map(|i| {
                let t = i as f32 / 24.0 * std::f32::consts::TAU;
                (50.0 + 30.0 * t.cos(), 50.0 + 30.0 * t.sin())
            })
            .collect()
    }

    fn templates() -> Vec<StrokeTemplate> {
        vec![
            StrokeTemplate::new("next", line_right()),
            StrokeTemplate::new("previous", line_left()),
            StrokeTemplate::new("lookup", circle()),
        ]
    }

    #[test]
    fn horizontal_strokes_match_direction() {
        // Slightly wobbly rightward stroke, different size/place.
        let stroke: Vec<Pt> = (0..12)
            .map(|i| (200.0 + i as f32 * 7.0, 300.0 + (i % 2) as f32 * 3.0))
            .collect();
        let (name, distance) = recognize(&stroke, &templates()).unwrap();
        assert_eq!(name, "next");
        assert!(distance < 0.2, "distance {distance}");
    }

    #[test]
    fn leftward_strokes_match_previous_not_next() {
        let stroke: Vec<Pt> = (0..12)
            .map(|i| (300.0 - i as f32 * 7.0, 120.0 + (i % 2) as f32 * 3.0))
            .collect();
        let (name, _) = recognize(&stroke, &templates()).unwrap();
        assert_eq!(name, "previous");
    }

    #[test]
    fn circle_matches_lookup_not_lines() {
        let (name, _) = recognize(&circle(), &templates()).unwrap();
        assert_eq!(name, "lookup");
    }

    #[test]
    fn scale_and_translation_do_not_matter() {
        let small: Vec<Pt> = (0..8).map(|i| (i as f32 * 2.0, 5.0)).collect();
        let big: Vec<Pt> = (0..8).map(|i| (i as f32 * 200.0, 500.0)).collect();
        let d_small = normalize(&small);
        let d_big = normalize(&big);
        assert_eq!(d_small.len(), d_big.len());
        assert!(mean_distance(&d_small, &d_big) < 1e-4);
    }

    #[test]
    fn degenerate_strokes_match_nothing() {
        assert!(recognize(&[], &templates()).is_none());
        assert!(recognize(&[(1.0, 1.0)], &templates()).is_none());
        assert!(recognize(&line_right(), &[]).is_none());
    }
}
