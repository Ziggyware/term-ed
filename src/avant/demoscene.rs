//! AV-83 — Ultra Luxe Demoscene.
//!
//! A modern elite demo-scene (64K-intro) treatment for the agent
//! panel's presentation rows: chrome text sweeping with a sine
//! highlight, copper-bar gradient bands, a living plasma field,
//! and a twinkling starfield scrolling past the lead. Everything
//! is a pure function of (tick, x, y, seed) over fixed luxe colour
//! ramps, so the host can paint truecolor spans per character
//! without any state — and tests can pin the invariants (ranges,
//! wrap-around, band motion, determinism) without a terminal.
//!
//! Semantic colours stay semantic: diff signs keep their red/green
//! (AV-82 sheets), status faces keep the palette; luxe frames and
//! gradients the *presentation* layer around them — stage header
//! bar, face chrome, sheet headers, courier route.

/// An RGB triple (host maps to its truecolor type).
pub type Rgb = (u8, u8, u8);

/// Chrome ramp: gunmetal → ice → white-hot → steel blue.
pub const CHROME_STOPS: [Rgb; 4] = [
    (110, 122, 148),
    (232, 242, 255),
    (158, 188, 255),
    (250, 250, 255),
];
/// Plasma ramp: deep violet → magenta → ember → gold.
pub const PLASMA_STOPS: [Rgb; 5] = [
    (26, 10, 54),
    (96, 28, 140),
    (205, 24, 130),
    (255, 122, 24),
    (255, 214, 64),
];
/// Copper ramp: dark bronze → copper → rose gold → champagne.
pub const COPPER_STOPS: [Rgb; 4] = [(26, 12, 6), (122, 54, 16), (196, 116, 52), (255, 196, 110)];
/// Title stamped into the copper header bar.
pub const LUXE_TITLE: &str = "✦ 32K ULTRA LUXE ✦";

fn lerp(a: u8, b: u8, t: f64) -> u8 {
    (a as f64 + (b as f64 - a as f64) * t)
        .round()
        .clamp(0.0, 255.0) as u8
}

/// Scale a colour by `factor` (clamped to 0..1).
pub fn dim_rgb(c: Rgb, factor: f64) -> Rgb {
    let f = factor.clamp(0.0, 1.0);
    (
        (c.0 as f64 * f).round() as u8,
        (c.1 as f64 * f).round() as u8,
        (c.2 as f64 * f).round() as u8,
    )
}

/// Cyclic gradient over `stops` at `t` (wraps every 1.0, negatives
/// included). `t = 0` lands exactly on the first stop.
pub fn gradient(stops: &[Rgb], t: f64) -> Rgb {
    if stops.is_empty() {
        return (0, 0, 0);
    }
    if stops.len() == 1 {
        return stops[0];
    }
    let n = stops.len() as f64;
    let pos = t.rem_euclid(1.0) * n;
    let i = (pos as usize) % stops.len();
    let f = pos - pos.floor();
    let (a, b) = (stops[i], stops[(i + 1) % stops.len()]);
    (lerp(a.0, b.0, f), lerp(a.1, b.1, f), lerp(a.2, b.2, f))
}

/// Chrome highlight for column `x` at `tick`: the ramp sweeps
/// along the row while a sine highlight band races through it —
/// the classic demoscene chrome-text sheen.
pub fn chrome_color(tick: f64, x: usize) -> Rgb {
    let base = gradient(&CHROME_STOPS, x as f64 * 0.011 + tick * 0.021);
    let band = 0.45 + 0.55 * (0.5 + 0.5 * (x as f64 * 0.30 - tick * 2.4).sin());
    dim_rgb(base, band)
}

/// Copper-bar colour at (`x`, `y`, `tick`): gradient bands scroll
/// vertically (the demo-scene copper list), bright core fading to
/// dark bronze between bands, hue drifting along the row.
pub fn copper_color(tick: f64, x: usize, y: usize) -> Rgb {
    let v = 0.5 + 0.5 * (y as f64 * 0.55 - tick * 1.7).sin();
    let base = gradient(&COPPER_STOPS, x as f64 * 0.004 + v * 0.55);
    dim_rgb(base, 0.30 + 0.70 * v.powf(1.5))
}

/// Plasma field value in 0..1: four sine waves interfering —
/// cheap, endless, and deterministic.
pub fn plasma_value(x: f64, y: f64, tick: f64) -> f64 {
    let s = (x * 0.30 + tick).sin()
        + (y * 0.42 - tick * 0.7).sin()
        + ((x + y) * 0.16 + tick * 0.5).sin()
        + ((x * x + y * y) * 0.015 - tick * 0.9).sin();
    (s * 0.25) * 0.5 + 0.5
}

/// Plasma colour at (`x`, `y`, `tick`) through the luxe ramp.
pub fn plasma_color(x: f64, y: f64, tick: f64) -> Rgb {
    gradient(&PLASMA_STOPS, plasma_value(x, y, tick))
}

/// Vectorball bounce height in 0..1 at `tick` (|sin| arc): the
/// travelling envelope's hop phase for hosts that bounce it.
pub fn vectorball_height(tick: f64) -> f64 {
    (tick * 2.2).sin().abs()
}

/// Trail glyph `back` cells behind the vectorball envelope,
/// fading from dotted to blank.
pub fn trail_glyph(back: usize) -> char {
    match back {
        0 | 1 => '·',
        2 => '.',
        _ => ' ',
    }
}

/// Frame counter at 60 fps from the tick clock (readout strip).
pub fn frame_counter(tick: f64) -> u64 {
    (tick.max(0.0) * 60.0) as u64
}

/// Rotating palette scene name for the readout strip: a new
/// "part" every 10 seconds, cycling CHROME → PLASMA → COPPER →
/// AURORA like a demo's part list.
pub fn palette_name(tick: f64) -> &'static str {
    const NAMES: [&str; 4] = ["CHROME", "PLASMA", "COPPER", "AURORA"];
    NAMES[((tick.max(0.0) / 10.0) as usize) % NAMES.len()]
}

/// Starfield width tied to activity 0..1: 3 columns idle,
/// 11 columns at full bustle (clamped outside the range).
pub fn sparkle_width(activity: f64) -> usize {
    3 + (activity.clamp(0.0, 1.0) * 8.0).round() as usize
}

fn splitmix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Scrolling starfield suffix of exactly `width` columns: `✦`/`✧`
/// stars at hash-pinned cells drifting left as `tick` advances
/// (2 columns per second). Deterministic in (`seed`, `tick`).
pub fn sparkle_suffix(width: usize, tick: f64, seed: u64) -> String {
    let scroll = (tick * 2.0) as i64;
    let mut out = String::with_capacity(width * 3);
    for col in 0..width {
        let cell = (col as i64 + scroll).rem_euclid(1_000_003) as u64;
        let h = splitmix(seed ^ cell.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        out.push(if h.is_multiple_of(23) {
            '✦'
        } else if h.is_multiple_of(29) {
            '✧'
        } else {
            ' '
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradient_wraps_and_lerps() {
        let stops = [(0u8, 0, 0), (100, 200, 40)];
        assert_eq!(gradient(&stops, 0.0), (0, 0, 0));
        assert_eq!(gradient(&stops, 1.0), (0, 0, 0), "wraps to the first stop");
        assert_eq!(gradient(&stops, -1.0), (0, 0, 0));
        // Halfway around the cycle sits between the two stops,
        // whichever leg of the loop it lands on.
        let mid = gradient(&stops, 0.25);
        assert_eq!(mid, (50, 100, 20));
        assert_eq!(gradient(&[], 0.5), (0, 0, 0));
        assert_eq!(gradient(&[(7, 8, 9)], 0.3), (7, 8, 9));
    }

    #[test]
    fn chrome_sheen_sweeps_the_row() {
        let row: Vec<Rgb> = (0..24).map(|x| chrome_color(1.0, x)).collect();
        assert!(
            row.windows(2).any(|w| w[0] != w[1]),
            "highlight must vary along x"
        );
        assert_ne!(
            chrome_color(1.0, 4),
            chrome_color(3.0, 4),
            "band must move with tick"
        );
        assert_eq!(chrome_color(2.5, 9), chrome_color(2.5, 9), "deterministic");
    }

    #[test]
    fn copper_bands_scroll_vertically() {
        let a: Vec<Rgb> = (0..8).map(|y| copper_color(0.0, 3, y)).collect();
        let b: Vec<Rgb> = (0..8).map(|y| copper_color(2.0, 3, y)).collect();
        assert_ne!(a, b, "copper list must scroll with tick");
        assert_eq!(copper_color(1.25, 5, 5), copper_color(1.25, 5, 5));
        assert!(
            a.iter().any(|c| c.0 > 100),
            "a bright band core exists: {a:?}"
        );
    }

    #[test]
    fn plasma_stays_in_range_and_evolves() {
        for ti in 0..40 {
            let t = ti as f64 * 0.37;
            for xi in 0..12 {
                let v = plasma_value(xi as f64 * 1.7, xi as f64 * 0.9, t);
                assert!((0.0..=1.0).contains(&v), "plasma {v} out of range");
            }
        }
        assert_ne!(plasma_color(3.0, 1.0, 0.0), plasma_color(3.0, 1.0, 2.5));
        assert_eq!(plasma_color(3.0, 1.0, 1.5), plasma_color(3.0, 1.0, 1.5));
    }

    #[test]
    fn starfield_scrolls_deterministically() {
        let s = sparkle_suffix(48, 1.0, 7);
        assert_eq!(s.chars().count(), 48);
        assert_eq!(s, sparkle_suffix(48, 1.0, 7));
        // Somewhere in a long-enough sky, stars appear and drift:
        // the suffix at a later tick differs, and differs by seed.
        let later = sparkle_suffix(48, 6.0, 7);
        assert_ne!(s, later);
        assert_ne!(s, sparkle_suffix(48, 1.0, 8));
        let sky: String = (0..30)
            .map(|i| sparkle_suffix(64, i as f64 * 0.5, 99))
            .collect();
        assert!(sky.contains('✦'), "a starfield with no stars is just space");
        assert_eq!(sparkle_suffix(0, 1.0, 7), "");
    }

    #[test]
    fn vectorball_bounces_with_a_fading_trail() {
        for i in 0..50 {
            let h = vectorball_height(i as f64 * 0.31);
            assert!((0.0..=1.0).contains(&h), "{h}");
        }
        assert_ne!(vectorball_height(0.2), vectorball_height(1.1));
        assert_eq!(trail_glyph(0), '·');
        assert_eq!(trail_glyph(1), '·');
        assert_eq!(trail_glyph(2), '.');
        assert_eq!(trail_glyph(9), ' ');
        // Raster profile: copper varies along a row at fixed tick.
        let row: Vec<Rgb> = (0..16).map(|x| copper_color(1.0, x, 0)).collect();
        assert!(row.windows(2).any(|w| w[0] != w[1]), "raster must shimmer");
    }

    #[test]
    fn readout_helpers_count_rotate_and_scale() {
        assert_eq!(frame_counter(0.0), 0);
        assert_eq!(frame_counter(1.5), 90);
        assert_eq!(frame_counter(-3.0), 0, "negative ticks clamp");
        assert_eq!(palette_name(0.0), "CHROME");
        assert_eq!(palette_name(10.0), "PLASMA");
        assert_eq!(palette_name(25.0), "COPPER");
        assert_eq!(palette_name(40.0), "CHROME", "parts cycle");
        assert_eq!(sparkle_width(0.0), 3);
        assert_eq!(sparkle_width(0.5), 7);
        assert_eq!(sparkle_width(1.0), 11);
        assert_eq!(sparkle_width(2.0), 11, "clamped high");
        assert_eq!(sparkle_width(-1.0), 3, "clamped low");
    }

    #[test]
    fn luxe_title_announces_the_scene() {
        assert!(LUXE_TITLE.contains("32K"));
        assert!(LUXE_TITLE.contains("ULTRA LUXE"));
    }
}
