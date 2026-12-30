//! AV-82 — Paper Post Couriers.
//!
//! A paper-trail view of the agent transcript. Doc edits render as
//! red/green lines on ruled sheets — punched holes and a torn header
//! on top, the classic red margin rule down the side, a stamp line
//! at the bottom — and user messages ride in as paper slips. When
//! sub-agents are delegated work, they stop being abstract cards and
//! become couriers: an envelope travels the route from the post
//! (the user) through each running helper to the lead, animated by
//! the frame tick the host passes in.
//!
//! Everything here is pure string math over plain-data snapshots
//! ([`CourierSnap`], tick seconds): deterministic, allocation-light,
//! and testable without a terminal. Colouring is the host's job —
//! the panel styles the sheet rows and the route row from its
//! palette; this core only decides *what the paper says and where
//! the envelope is*.

/// The red margin rule down the left edge of a sheet.
pub const MARGIN_GLYPH: char = '║';
/// Punched binder holes stamped on every sheet header.
pub const HOLES: &str = "○○○";
/// The travelling envelope: user paper in transit to the lead.
pub const ENVELOPE: char = '✉';
/// Satchel glyph for a courier currently carrying the post.
pub const SATCHEL_CARRYING: char = '▣';
/// Satchel glyph for a courier whose delivery is filed.
pub const SATCHEL_DONE: char = '▢';
/// Seconds the envelope spends on each leg of the route.
const LEG_SECS: f64 = 1.4;
/// Separator drawn between route stops (label text sits between).
const ARROW: &str = " ──▸ ";

/// One sub-agent courier on the route, as the host sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CourierSnap {
    pub name: String,
    /// A delegated task is currently running: the envelope is in
    /// transit and animates along the route.
    pub carrying: bool,
}

/// Header strip for one diff sheet: punched holes, a pixel tape tab,
/// the file label, and a ruled tail filling the row width.
/// Truncated (by chars) when the panel is narrow.
pub fn sheet_header(label: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let head = format!("{HOLES} ▚ sheet · {label} ");
    let head_len = head.chars().count();
    if head_len >= width {
        return head.chars().take(width).collect();
    }
    let mut out = head;
    out.push_str(&"─".repeat(width - head_len));
    out
}

/// Stamp line closing a diff sheet: how many lines the stamp filed.
pub fn sheet_footer(added: usize, removed: usize) -> String {
    format!("✎ filed: +{added} −{removed}")
}

/// Short archival stamp for a sheet: a 4-hex FNV-1a fragment of the
/// file label, so two sheets for the same path filed at different
/// times are distinguishable in the transcript at a glance.
pub fn sheet_stamp(label: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for b in label.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    format!("#{:04x}", h & 0xffff)
}

/// The courier route row: `⌂ post ──▸ helper ──▸ termed` with the
/// envelope `✉` travelling the legs. While any courier is carrying,
/// the envelope cycles app → couriers → lead, one leg per
/// [`LEG_SECS`], then loops; when every courier is done, it rests
/// at the lead (delivered). `None` when nobody is on the route.
pub fn courier_route(
    app_label: &str,
    couriers: &[CourierSnap],
    lead_label: &str,
    tick: f64,
) -> Option<String> {
    if couriers.is_empty() {
        return None;
    }
    let mut stops: Vec<String> = Vec::with_capacity(couriers.len() + 2);
    stops.push(format!("⌂ {app_label}"));
    for c in couriers {
        let name = if c.name.is_empty() { "helper" } else { &c.name };
        // Satchel: ▣ while carrying the post, ▢ once filed.
        let glyph = if c.carrying {
            SATCHEL_CARRYING
        } else {
            SATCHEL_DONE
        };
        stops.push(format!("{name} {glyph}"));
    }
    stops.push(lead_label.to_string());

    // Char columns where each stop label starts/ends in the joined
    // row. The envelope only ever rides the separator gaps between
    // stops — labels are never overwritten, so names stay readable
    // at every tick.
    let mut starts: Vec<usize> = Vec::with_capacity(stops.len());
    let mut col = 0usize;
    for (i, stop) in stops.iter().enumerate() {
        if i > 0 {
            col += ARROW.chars().count();
        }
        starts.push(col);
        col += stop.chars().count();
    }
    let ends: Vec<usize> = stops
        .iter()
        .enumerate()
        .map(|(i, s)| starts[i] + s.chars().count())
        .collect();

    let mut row: Vec<char> = stops.join(ARROW).chars().collect();

    let carrying = couriers.iter().any(|c| c.carrying);
    let (env_col, mut burst_cols) = if !carrying {
        // Delivered: resting in the gap just before the lead, with
        // a delivery burst twinkling in the ruled line behind it.
        let s = starts.last().copied().unwrap_or(0);
        let mut cols = Vec::new();
        if s >= 4 {
            cols.push(s - 4);
            cols.push(s - 3);
        }
        (s.saturating_sub(1), cols)
    } else {
        let legs = stops.len() - 1;
        let phase = if tick > 0.0 { tick / LEG_SECS } else { 0.0 };
        let leg = (phase as usize) % legs;
        let frac = phase.fract();
        let from = ends[leg] as f64;
        let to = (starts[leg + 1] - 1) as f64;
        let col = (from + (to - from) * frac) as usize;
        // Final approach: sparkle burst ahead of the envelope.
        let burst: Vec<usize> = if leg == legs - 1 && frac > 0.7 {
            ((col + 1)..=(col + 2).min(starts[leg + 1] - 1)).collect()
        } else {
            Vec::new()
        };
        (col, burst)
    };
    let env_idx = env_col.min(row.len().saturating_sub(1));
    if let Some(slot) = row.get_mut(env_idx) {
        *slot = ENVELOPE;
    }
    // Delivery burst: twinkling sparkles stamped into separator
    // chars around the envelope (labels never touched), cycling
    // with the tick bucket.
    let bucket = (tick.max(0.0) / 0.35) as u64;
    for (i, col) in burst_cols.drain(..).enumerate() {
        let glyph = ['✦', '·', '✧', ' '][((bucket * 2 + i as u64) % 4) as usize];
        if let Some(slot) = row.get_mut(col)
            && (*slot == '─' || *slot == ' ')
        {
            *slot = glyph;
        }
    }
    Some(row.into_iter().collect())
}

/// Instrumentation line under the route: the current leg, each
/// courier's satchel state, and the lead — or, once every courier
/// is done, the filed stamp. Same leg math as [`courier_route`]
/// (legs cycle post → couriers → lead); `None` without couriers.
pub fn route_detail(couriers: &[CourierSnap], lead_label: &str, tick: f64) -> Option<String> {
    if couriers.is_empty() {
        return None;
    }
    if !couriers.iter().any(|c| c.carrying) {
        return Some(format!("✉ delivered ▸ {lead_label} · filed"));
    }
    let legs = couriers.len() + 1;
    let phase = if tick > 0.0 { tick / LEG_SECS } else { 0.0 };
    let leg = (phase as usize) % legs;
    let mut parts: Vec<String> = Vec::with_capacity(couriers.len() + 2);
    parts.push(format!("leg {}/{}", leg + 1, legs));
    for c in couriers {
        let name = if c.name.is_empty() { "helper" } else { &c.name };
        let glyph = if c.carrying {
            SATCHEL_CARRYING
        } else {
            SATCHEL_DONE
        };
        parts.push(format!("{name} {glyph}"));
    }
    parts.push(format!("▸ {lead_label}"));
    Some(parts.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn courier(name: &str, carrying: bool) -> CourierSnap {
        CourierSnap {
            name: name.into(),
            carrying,
        }
    }

    #[test]
    fn sheet_header_is_punched_ruled_and_exact_width() {
        let h = sheet_header("src/x.rs", 30);
        assert_eq!(h.chars().count(), 30);
        assert!(h.starts_with(HOLES), "{h}");
        assert!(h.contains("src/x.rs"), "{h}");
        assert!(h.ends_with('─'), "{h}");
        // Narrow panels truncate instead of overflowing.
        let tiny = sheet_header("a/very/long/path/to/file.rs", 10);
        assert_eq!(tiny.chars().count(), 10);
        assert_eq!(sheet_header("x", 0), "");
    }

    #[test]
    fn sheet_footer_counts_the_stamp() {
        assert_eq!(sheet_footer(4, 2), "✎ filed: +4 −2");
        assert_eq!(sheet_footer(0, 0), "✎ filed: +0 −0");
    }

    #[test]
    fn sheet_stamp_is_a_stable_path_fragment() {
        let stamp = sheet_stamp("src/main.rs");
        assert_eq!(stamp.len(), 5);
        assert!(stamp.starts_with('#'), "{stamp}");
        assert!(stamp[1..].chars().all(|c| c.is_ascii_hexdigit()), "{stamp}");
        assert_eq!(stamp, sheet_stamp("src/main.rs"), "deterministic");
        assert_ne!(stamp, sheet_stamp("src/other.rs"));
    }

    #[test]
    fn route_detail_reports_leg_satchel_and_delivery() {
        assert!(route_detail(&[], "termed", 0.0).is_none());
        let couriers = [courier("helper", true), courier("scout", false)];
        // t=0.1: first leg (post → helper), satchels shown per courier.
        let d = route_detail(&couriers, "termed", 0.1).unwrap();
        assert!(d.starts_with("leg 1/3"), "{d}");
        assert!(d.contains("helper ▣"), "{d}");
        assert!(d.contains("scout ▢"), "{d}");
        assert!(d.contains("▸ termed"), "{d}");
        // Two legs later the loop is on the final approach.
        let d = route_detail(&couriers, "termed", 2.0 * LEG_SECS + 0.1).unwrap();
        assert!(d.starts_with("leg 3/3"), "{d}");
        // All filed: the delivery stamp.
        let done = [courier("helper", false)];
        let d = route_detail(&done, "termed", 5.0).unwrap();
        assert_eq!(d, "✉ delivered ▸ termed · filed");
    }

    #[test]
    fn courier_route_needs_a_courier() {
        assert!(courier_route("post", &[], "termed", 0.0).is_none());
        let one = [courier("helper", true)];
        assert!(courier_route("post", &one, "termed", 0.0).is_some());
    }

    #[test]
    fn envelope_travels_and_rests_when_delivered() {
        let couriers = [courier("helper", true), courier("scout", true)];
        let route = |t: f64| courier_route("post", &couriers, "termed", t).unwrap();
        let pos = |s: &str| s.chars().position(|c| c == ENVELOPE).unwrap();
        let early = pos(&route(0.01));
        let mid = pos(&route(LEG_SECS + 0.01));
        let late = pos(&route(2.0 * LEG_SECS + 0.01));
        assert!(
            early < mid && mid < late,
            "envelope must travel: {early} {mid} {late}"
        );
        assert_eq!(route(1.0).chars().filter(|c| *c == ENVELOPE).count(), 1);
        // Deterministic per tick.
        assert_eq!(route(2.37), route(2.37));
        // Nobody carrying: delivered — the envelope rests in the
        // gap just before the lead, label intact.
        let done = [courier("helper", false)];
        let row = courier_route("post", &done, "termed", 99.0).unwrap();
        let lead_at = row[..row.find("termed").unwrap()].chars().count();
        assert_eq!(pos(&row), lead_at - 1, "{row}");
        // Empty names fall back to a generic helper.
        let anon = [courier("", true)];
        let row = courier_route("post", &anon, "termed", 0.0).unwrap();
        assert!(row.contains("helper"), "{row}");
    }

    #[test]
    fn couriers_wear_satchel_glyphs() {
        let couriers = [courier("helper", true), courier("scout", false)];
        let row = courier_route("post", &couriers, "termed", 0.5).unwrap();
        assert!(row.contains("helper ▣"), "{row}");
        assert!(row.contains("scout ▢"), "{row}");
        assert_eq!(SATCHEL_CARRYING, '▣');
        assert_eq!(SATCHEL_DONE, '▢');
    }

    #[test]
    fn delivery_burst_twinkle() {
        // Delivered: over a few seconds the resting envelope
        // sparkles at least once in the ruled line behind it.
        let done = [courier("helper", false)];
        let any_burst = (0..20).any(|i| {
            let row = courier_route("post", &done, "termed", i as f64 * 0.35).unwrap();
            row.contains('✦') || row.contains('✧')
        });
        assert!(any_burst, "delivered envelope never sparkled");
        // Labels survive every tick of the sweep, satchels included,
        // and there is exactly one envelope on the route.
        let couriers = [courier("helper", true), courier("scout", true)];
        for i in 0..90 {
            let row = courier_route("post", &couriers, "termed", i as f64 * 0.11).unwrap();
            assert!(
                row.contains("helper") && row.contains("scout") && row.contains("termed"),
                "t={i}: {row}"
            );
            assert_eq!(row.chars().filter(|c| *c == ENVELOPE).count(), 1, "{row}");
        }
    }
}
