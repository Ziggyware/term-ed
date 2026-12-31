//! Theme / design-system lab and accessibility audit (UE-298/299, shared core).
//!
//! Everything here works on plain `(u8, u8, u8)` sRGB tuples so either
//! surface can feed it from `crate::theme::rgb(palette.<field>)` (or a
//! syntax-scope color) and render the results without this module knowing
//! about ratatui, egui, or syntect types. It provides:
//!
//! * hex parsing/formatting (`#rgb`, `#rrggbb`, with or without `#`);
//! * WCAG 2.x relative luminance, contrast ratios and grades;
//! * a worst-first audit of named design tokens against a background,
//!   with an automatic lightness fix that preserves hue/saturation;
//! * HSL conversion and classic hue harmonies for palette design;
//! * color-vision-deficiency simulation (protanopia, deuteranopia,
//!   tritanopia, achromatopsia) and a distinguishability distance;
//! * export to a VS Code-style color-theme JSON document and to CSS
//!   custom properties, plus parsing of theme JSON back into tokens.
//!
//! No function here mutates a live theme; callers decide what to apply.

/// An sRGB color as `(red, green, blue)`, each channel `0..=255`.
pub type Rgb = (u8, u8, u8);

/// HSL color: hue in degrees `0.0..360.0`, saturation and lightness
/// each `0.0..=1.0`.
pub type Hsl = (f64, f64, f64);

// ------------------------------------------------------------------- hex

/// Parse `#rgb`, `#rrggbb`, `rgb` or `rrggbb` (case-insensitive,
/// surrounding whitespace ignored) into an RGB tuple.
///
/// Returns `None` for any other length or non-hex characters; never
/// panics on non-ASCII input.
pub fn parse_hex(s: &str) -> Option<Rgb> {
    let s = s.trim().trim_start_matches('#');
    let bytes = s.as_bytes();
    let nibble = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    match bytes.len() {
        3 => {
            let r = nibble(bytes[0])?;
            let g = nibble(bytes[1])?;
            let b = nibble(bytes[2])?;
            Some(((r << 4) | r, (g << 4) | g, (b << 4) | b))
        }
        6 => {
            let pair = |i: usize| -> Option<u8> {
                Some((nibble(bytes[i])? << 4) | nibble(bytes[i + 1])?)
            };
            Some((pair(0)?, pair(2)?, pair(4)?))
        }
        _ => None,
    }
}

/// Format a color as lowercase `#rrggbb`.
pub fn to_hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}

// ------------------------------------------------- WCAG luminance/contrast

/// WCAG 2.x relative luminance of an sRGB color, in `0.0..=1.0`.
///
/// Each channel is linearized (`c / 12.92` below the sRGB knee,
/// `((c + 0.055) / 1.055) ^ 2.4` above it) and combined with the
/// Rec. 709 coefficients `0.2126 / 0.7152 / 0.0722`. This is the
/// perceptually correct luminance for contrast work, unlike the quick
/// luma approximation in `crate::theme::luminance`.
pub fn relative_luminance(c: Rgb) -> f64 {
    fn linear(channel: u8) -> f64 {
        let c = channel as f64 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * linear(c.0) + 0.7152 * linear(c.1) + 0.0722 * linear(c.2)
}

/// WCAG contrast ratio between two colors, in `1.0..=21.0`.
/// Symmetric: argument order does not matter.
pub fn contrast_ratio(a: Rgb, b: Rgb) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// WCAG grade for a contrast ratio: `"AAA"`, `"AA"` or `"fail"`.
///
/// Normal text needs 4.5:1 for AA and 7:1 for AAA; large text
/// (>= 18pt, or 14pt bold) needs 3:1 for AA and 4.5:1 for AAA.
pub fn wcag_grade(ratio: f64, large_text: bool) -> &'static str {
    let (aa, aaa) = if large_text { (3.0, 4.5) } else { (4.5, 7.0) };
    if ratio >= aaa {
        "AAA"
    } else if ratio >= aa {
        "AA"
    } else {
        "fail"
    }
}

/// True when a color reads as "dark" (relative luminance below the
/// midpoint where black and white text contrast equally, ~0.179).
pub fn is_dark(c: Rgb) -> bool {
    relative_luminance(c) < 0.179
}

/// Whichever of pure black / pure white text contrasts better on `bg`.
pub fn best_text_on(bg: Rgb) -> Rgb {
    if contrast_ratio((0, 0, 0), bg) >= contrast_ratio((255, 255, 255), bg) {
        (0, 0, 0)
    } else {
        (255, 255, 255)
    }
}

// ------------------------------------------------------------------- audit

/// One token's contrast verdict against a background.
#[derive(Clone, Debug, PartialEq)]
pub struct TokenAudit {
    pub token: String,
    pub fg: Rgb,
    pub bg: Rgb,
    pub ratio: f64,
    /// Grade for normal-size text (see [`wcag_grade`]).
    pub grade: &'static str,
}

impl TokenAudit {
    /// One-line human summary, e.g.
    /// `sidebar_dim #8b8b8b on #252526  4.62:1  AA`.
    pub fn line(&self) -> String {
        format!(
            "{} {} on {}  {:.2}:1  {}",
            self.token,
            to_hex(self.fg),
            to_hex(self.bg),
            self.ratio,
            self.grade
        )
    }

    /// True when this token fails WCAG AA for normal text.
    pub fn fails_aa(&self) -> bool {
        self.grade == "fail"
    }
}

/// Audit every `(token, color)` pair against `background`, sorted
/// worst-first (lowest contrast first) so the problems surface at the
/// top of any list UI. Ties break by token name for stable output.
pub fn audit_tokens(tokens: &[(String, Rgb)], background: Rgb) -> Vec<TokenAudit> {
    let mut audits: Vec<TokenAudit> = tokens
        .iter()
        .map(|(token, fg)| {
            let ratio = contrast_ratio(*fg, background);
            TokenAudit {
                token: token.clone(),
                fg: *fg,
                bg: background,
                ratio,
                grade: wcag_grade(ratio, false),
            }
        })
        .collect();
    audits.sort_by(|a, b| {
        a.ratio
            .partial_cmp(&b.ratio)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.token.cmp(&b.token))
    });
    audits
}

/// Summary counts for an audit: `(aaa, aa, fail)`.
pub fn audit_counts(audits: &[TokenAudit]) -> (usize, usize, usize) {
    let mut counts = (0usize, 0usize, 0usize);
    for audit in audits {
        match audit.grade {
            "AAA" => counts.0 += 1,
            "AA" => counts.1 += 1,
            _ => counts.2 += 1,
        }
    }
    counts
}

/// One-line audit summary for status bars / report headers.
pub fn audit_summary(audits: &[TokenAudit]) -> String {
    let (aaa, aa, fail) = audit_counts(audits);
    format!(
        "{} tokens audited: {aaa} AAA, {aa} AA, {fail} failing AA",
        audits.len()
    )
}

// --------------------------------------------------------------------- HSL

/// Convert RGB to HSL (hue degrees `0..360`, saturation/lightness `0..=1`).
pub fn rgb_to_hsl(c: Rgb) -> Hsl {
    let r = c.0 as f64 / 255.0;
    let g = c.1 as f64 / 255.0;
    let b = c.2 as f64 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let lightness = (max + min) / 2.0;
    if (max - min).abs() < f64::EPSILON {
        return (0.0, 0.0, lightness);
    }
    let delta = max - min;
    let saturation = if lightness > 0.5 {
        delta / (2.0 - max - min)
    } else {
        delta / (max + min)
    };
    let hue = if max == r {
        60.0 * (((g - b) / delta) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    (hue.rem_euclid(360.0), saturation, lightness)
}

/// Convert HSL back to RGB. Hue wraps; saturation/lightness clamp.
pub fn hsl_to_rgb(hsl: Hsl) -> Rgb {
    let (h, s, l) = (
        hsl.0.rem_euclid(360.0),
        hsl.1.clamp(0.0, 1.0),
        hsl.2.clamp(0.0, 1.0),
    );
    let chroma = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = chroma * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - chroma / 2.0;
    let (r, g, b) = if h < 60.0 {
        (chroma, x, 0.0)
    } else if h < 120.0 {
        (x, chroma, 0.0)
    } else if h < 180.0 {
        (0.0, chroma, x)
    } else if h < 240.0 {
        (0.0, x, chroma)
    } else if h < 300.0 {
        (x, 0.0, chroma)
    } else {
        (chroma, 0.0, x)
    };
    let channel = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    (channel(r), channel(g), channel(b))
}

/// Rotate a color's hue by `degrees` (may be negative), keeping its
/// saturation and lightness.
pub fn shift_hue(c: Rgb, degrees: f64) -> Rgb {
    let (h, s, l) = rgb_to_hsl(c);
    hsl_to_rgb((h + degrees, s, l))
}

/// Move a color's HSL lightness by `delta` (clamped to `0..=1`).
pub fn adjust_lightness(c: Rgb, delta: f64) -> Rgb {
    let (h, s, l) = rgb_to_hsl(c);
    hsl_to_rgb((h, s, l + delta))
}

/// Linear blend: `t = 0` gives `a`, `t = 1` gives `b` (clamped).
pub fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let blend = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round() as u8;
    (blend(a.0, b.0), blend(a.1, b.1), blend(a.2, b.2))
}

/// Classic hue harmonies of `base`, in a stable order:
/// complementary (+180), analogous (-30, +30), triadic (+120, +240),
/// split-complementary (+150, +210). Saturation/lightness are kept,
/// so every harmony color sits at the same visual weight as the base.
pub fn harmonies(base: Rgb) -> Vec<(String, Rgb)> {
    [
        ("complementary", 180.0),
        ("analogous-30", -30.0),
        ("analogous+30", 30.0),
        ("triadic+120", 120.0),
        ("triadic+240", 240.0),
        ("split-complementary+150", 150.0),
        ("split-complementary+210", 210.0),
    ]
    .iter()
    .map(|(name, degrees)| (name.to_string(), shift_hue(base, *degrees)))
    .collect()
}

// ------------------------------------------------------------- suggest_fix

/// Suggest the smallest lightness change to `fg` (hue and saturation
/// preserved) that reaches `target_ratio` contrast against `bg`.
///
/// Both directions are considered — darkening toward black and
/// lightening toward white — and whichever reaches the target with
/// the smaller lightness change wins. Each direction is binary
/// searched: on either side of the starting lightness the
/// "meets target" predicate is monotone (contrast is V-shaped in
/// lightness with its minimum where fg and bg luminances match), so
/// the search converges on the closest passing lightness.
///
/// If `fg` already meets the target it is returned unchanged. If
/// neither black nor white can reach the target against `bg`
/// (possible for extreme targets against mid-tone backgrounds), the
/// best-effort endpoint with the higher ratio is returned.
pub fn suggest_fix(fg: Rgb, bg: Rgb, target_ratio: f64) -> Rgb {
    if contrast_ratio(fg, bg) >= target_ratio {
        return fg;
    }
    let (h, s, l) = rgb_to_hsl(fg);
    let at = |lightness: f64| hsl_to_rgb((h, s, lightness));

    // Darkening: search [0, l] for the largest lightness that passes.
    let dark = if contrast_ratio(at(0.0), bg) >= target_ratio {
        let (mut lo, mut hi) = (0.0f64, l); // lo passes, hi fails
        for _ in 0..60 {
            let mid = (lo + hi) / 2.0;
            if contrast_ratio(at(mid), bg) >= target_ratio {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Some((l - lo, at(lo)))
    } else {
        None
    };

    // Lightening: search [l, 1] for the smallest lightness that passes.
    let light = if contrast_ratio(at(1.0), bg) >= target_ratio {
        let (mut lo, mut hi) = (l, 1.0f64); // lo fails, hi passes
        for _ in 0..60 {
            let mid = (lo + hi) / 2.0;
            if contrast_ratio(at(mid), bg) >= target_ratio {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        Some((hi - l, at(hi)))
    } else {
        None
    };

    match (dark, light) {
        (Some((d_delta, d)), Some((l_delta, lgt))) => {
            if d_delta <= l_delta {
                d
            } else {
                lgt
            }
        }
        (Some((_, d)), None) => d,
        (None, Some((_, lgt))) => lgt,
        (None, None) => {
            // Unreachable target: best effort is the better endpoint.
            let black = at(0.0);
            let white = at(1.0);
            if contrast_ratio(black, bg) >= contrast_ratio(white, bg) {
                black
            } else {
                white
            }
        }
    }
}

// ---------------------------------------------- color-vision simulation

/// Simulate how `c` appears under a color-vision deficiency.
///
/// `kind` is one of `"protanopia"` (no red cones), `"deuteranopia"`
/// (no green cones), `"tritanopia"` (no blue cones) or
/// `"achromatopsia"` (no color vision); matching is case-insensitive.
/// Unknown kinds return the color unchanged.
///
/// The dichromacy matrices are the widely used Viénot, Brettel &
/// Mollon (1999) reduced-form simulation matrices for sRGB (the same
/// matrices shipped by DaltonLens / color-blindness simulators
/// derived from Brettel, Viénot & Mollon 1997), applied directly in
/// gamma-encoded sRGB space. Achromatopsia uses Rec. 601 luma
/// weights. This is a design-check approximation, not a clinical
/// model.
pub fn simulate_color_blindness(c: Rgb, kind: &str) -> Rgb {
    // Rows are output R/G/B as mixes of input R/G/B.
    let matrix: [[f64; 3]; 3] = match kind.trim().to_ascii_lowercase().as_str() {
        "protanopia" => [
            [0.567, 0.433, 0.0],
            [0.558, 0.442, 0.0],
            [0.0, 0.242, 0.758],
        ],
        "deuteranopia" => [
            [0.625, 0.375, 0.0],
            [0.700, 0.300, 0.0],
            [0.0, 0.300, 0.700],
        ],
        "tritanopia" => [
            [0.950, 0.050, 0.0],
            [0.0, 0.433, 0.567],
            [0.0, 0.475, 0.525],
        ],
        "achromatopsia" => [
            [0.299, 0.587, 0.114],
            [0.299, 0.587, 0.114],
            [0.299, 0.587, 0.114],
        ],
        _ => return c,
    };
    let input = [c.0 as f64, c.1 as f64, c.2 as f64];
    let channel = |row: [f64; 3]| {
        (row[0] * input[0] + row[1] * input[1] + row[2] * input[2])
            .round()
            .clamp(0.0, 255.0) as u8
    };
    (channel(matrix[0]), channel(matrix[1]), channel(matrix[2]))
}

/// How distinguishable two colors remain under a simulated deficiency,
/// as a normalized RGB distance in `0.0..=1.0` (0 = identical under
/// simulation, 1 = black vs white). Use it to check that e.g. error
/// vs success colors do not collapse into each other for deuteranopes.
pub fn distinguishable(a: Rgb, b: Rgb, kind: &str) -> f64 {
    let sa = simulate_color_blindness(a, kind);
    let sb = simulate_color_blindness(b, kind);
    let dr = sa.0 as f64 - sb.0 as f64;
    let dg = sa.1 as f64 - sb.1 as f64;
    let db = sa.2 as f64 - sb.2 as f64;
    (dr * dr + dg * dg + db * db).sqrt() / (3.0f64 * 255.0 * 255.0).sqrt()
}

// ------------------------------------------------------------ export/parse

/// Export tokens as a VS Code-style color-theme JSON document
/// (pretty-printed): `name`, inferred `type` (`"dark"`/`"light"`,
/// from an `editor.background`/`background`/`bg` token when present),
/// and a `colors` object mapping each token to `#rrggbb`.
/// [`parse_theme_json`] reads this format back exactly.
pub fn export_theme_json(name: &str, tokens: &[(String, Rgb)]) -> String {
    let mut colors = serde_json::Map::new();
    for (token, color) in tokens {
        colors.insert(
            token.clone(),
            serde_json::Value::String(to_hex(*color)),
        );
    }
    let background = tokens
        .iter()
        .find(|(token, _)| {
            matches!(
                token.as_str(),
                "editor.background" | "background" | "bg"
            )
        })
        .map(|(_, color)| *color);
    let kind = match background {
        Some(bg) if !is_dark(bg) => "light",
        _ => "dark",
    };
    let doc = serde_json::json!({
        "$schema": "vscode://schemas/color-theme",
        "name": name,
        "type": kind,
        "colors": colors,
    });
    serde_json::to_string_pretty(&doc).unwrap_or_else(|_| "{}".to_string())
}

/// Export tokens as CSS custom properties under `:root`.
///
/// Token names are sanitized to kebab-case identifiers: lowercased,
/// runs of non-alphanumeric characters collapsed to one `-`, and a
/// leading digit (or empty result) prefixed so the property name is
/// always valid. E.g. `editor.background` -> `--editor-background`.
pub fn export_css_variables(tokens: &[(String, Rgb)]) -> String {
    let mut out = String::from(":root {\n");
    for (token, color) in tokens {
        out.push_str(&format!(
            "  --{}: {};\n",
            css_variable_name(token),
            to_hex(*color)
        ));
    }
    out.push_str("}\n");
    out
}

fn css_variable_name(token: &str) -> String {
    let mut name = String::new();
    let mut last_was_dash = true; // also trims leading separators
    for ch in token.chars() {
        if ch.is_ascii_alphanumeric() {
            name.push(ch.to_ascii_lowercase());
            last_was_dash = false;
        } else if !last_was_dash {
            name.push('-');
            last_was_dash = true;
        }
    }
    while name.ends_with('-') {
        name.pop();
    }
    if name.is_empty() {
        return "token".to_string();
    }
    if name.as_bytes()[0].is_ascii_digit() {
        return format!("c-{name}");
    }
    name
}

/// Parse theme JSON back into `(token, color)` pairs.
///
/// Accepted shapes:
/// * VS Code style: `{ "name": ..., "colors": { "token": "#rrggbb" } }`
///   (a `tokens` object is accepted as an alias for `colors`);
/// * flat token map: `{ "token": "#rrggbb", ... }` — non-string
///   values (metadata) are skipped, string values must be valid hex.
///
/// In a `colors`/`tokens` object every value must be a hex string;
/// anything else is an `Err` naming the token. Token order follows
/// the JSON object order as preserved by serde_json.
pub fn parse_theme_json(text: &str) -> Result<Vec<(String, Rgb)>, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("invalid theme JSON: {e}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "theme JSON must be an object".to_string())?;

    for key in ["colors", "tokens"] {
        if let Some(colors) = object.get(key) {
            let colors = colors
                .as_object()
                .ok_or_else(|| format!("theme '{key}' must be an object"))?;
            let mut tokens = Vec::with_capacity(colors.len());
            for (token, raw) in colors {
                let hex = raw.as_str().ok_or_else(|| {
                    format!("token '{token}' must be a hex string")
                })?;
                let color = parse_hex(hex)
                    .ok_or_else(|| format!("token '{token}' has invalid color '{hex}'"))?;
                tokens.push((token.clone(), color));
            }
            return Ok(tokens);
        }
    }

    // Flat token map: skip metadata (non-string values), but a string
    // that is not a color is almost certainly a typo worth reporting.
    let mut tokens = Vec::new();
    for (token, raw) in object {
        if let Some(hex) = raw.as_str() {
            // Well-known metadata keys in flat exports are not tokens.
            if matches!(token.as_str(), "name" | "type" | "$schema" | "author") {
                continue;
            }
            let color = parse_hex(hex)
                .ok_or_else(|| format!("token '{token}' has invalid color '{hex}'"))?;
            tokens.push((token.clone(), color));
        }
    }
    Ok(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens() -> Vec<(String, Rgb)> {
        vec![
            ("editor.background".to_string(), (0x1e, 0x1e, 0x1e)),
            ("editor.foreground".to_string(), (0xdc, 0xdc, 0xdc)),
            ("accent".to_string(), (0x00, 0x7a, 0xcc)),
        ]
    }

    #[test]
    fn parse_and_format_hex() {
        assert_eq!(parse_hex("#fff"), Some((255, 255, 255)));
        assert_eq!(parse_hex("0f8"), Some((0, 255, 136)));
        assert_eq!(parse_hex("#1E1E1E"), Some((30, 30, 30)));
        assert_eq!(parse_hex("  #007acc "), Some((0, 122, 204)));
        assert_eq!(parse_hex("#1234"), None);
        assert_eq!(parse_hex("#gggggg"), None);
        assert_eq!(parse_hex(""), None);
        assert_eq!(parse_hex("#ééé"), None);
        assert_eq!(to_hex((0, 122, 204)), "#007acc");
        assert_eq!(parse_hex(&to_hex((18, 52, 86))), Some((18, 52, 86)));
    }

    #[test]
    fn contrast_black_white_is_21() {
        let ratio = contrast_ratio((0, 0, 0), (255, 255, 255));
        assert!((ratio - 21.0).abs() < 0.01, "ratio was {ratio}");
        // Symmetric, and identical colors are 1:1.
        assert!((contrast_ratio((255, 255, 255), (0, 0, 0)) - 21.0).abs() < 0.01);
        assert!((contrast_ratio((128, 128, 128), (128, 128, 128)) - 1.0).abs() < 1e-9);
        assert!(relative_luminance((0, 0, 0)).abs() < 1e-9);
        assert!((relative_luminance((255, 255, 255)) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn wcag_grade_thresholds() {
        assert_eq!(wcag_grade(7.0, false), "AAA");
        assert_eq!(wcag_grade(6.99, false), "AA");
        assert_eq!(wcag_grade(4.5, false), "AA");
        assert_eq!(wcag_grade(4.49, false), "fail");
        assert_eq!(wcag_grade(4.5, true), "AAA");
        assert_eq!(wcag_grade(3.0, true), "AA");
        assert_eq!(wcag_grade(2.99, true), "fail");
    }

    #[test]
    fn audit_is_worst_first_with_grades() {
        let audits = audit_tokens(
            &[
                ("bright".to_string(), (255, 255, 255)),
                ("dim".to_string(), (60, 60, 60)),
                ("mid".to_string(), (160, 160, 160)),
            ],
            (0, 0, 0),
        );
        assert_eq!(audits[0].token, "dim");
        assert_eq!(audits[2].token, "bright");
        assert_eq!(audits[2].grade, "AAA");
        assert!(audits[0].line().contains("dim #3c3c3c on #000000"));
        let (aaa, _aa, fail) = audit_counts(&audits);
        assert_eq!(aaa, 1);
        assert_eq!(fail, 1);
        assert!(audit_summary(&audits).contains("3 tokens audited"));
    }

    #[test]
    fn suggest_fix_reaches_aa_and_preserves_hue() {
        // Dim blue-gray text on a dark background: must lighten to AA.
        let fg = (0x5a, 0x6b, 0x7d);
        let bg = (0x1e, 0x1e, 0x1e);
        assert!(contrast_ratio(fg, bg) < 4.5);
        let fixed = suggest_fix(fg, bg, 4.5);
        assert!(
            contrast_ratio(fixed, bg) >= 4.5,
            "fixed {} ratio {}",
            to_hex(fixed),
            contrast_ratio(fixed, bg)
        );
        let (h0, _, _) = rgb_to_hsl(fg);
        let (h1, _, _) = rgb_to_hsl(fixed);
        assert!((h0 - h1).abs() < 2.0, "hue drifted {h0} -> {h1}");
        // Already-passing colors are returned unchanged.
        assert_eq!(suggest_fix((255, 255, 255), bg, 4.5), (255, 255, 255));
        // Darkening direction: pale text on white must darken.
        let darkened = suggest_fix((200, 200, 200), (255, 255, 255), 4.5);
        assert!(contrast_ratio(darkened, (255, 255, 255)) >= 4.5);
        assert!(darkened.0 < 200);
        // Unreachable target returns a best-effort endpoint.
        let best = suggest_fix((128, 128, 128), (127, 127, 127), 21.0);
        assert!(best == (0, 0, 0) || best == (255, 255, 255));
    }

    #[test]
    fn hsl_round_trip_and_harmonies() {
        for c in [(255, 0, 0), (0, 122, 204), (87, 166, 74), (128, 128, 128)] {
            let back = hsl_to_rgb(rgb_to_hsl(c));
            assert!(
                (back.0 as i32 - c.0 as i32).abs() <= 1
                    && (back.1 as i32 - c.1 as i32).abs() <= 1
                    && (back.2 as i32 - c.2 as i32).abs() <= 1,
                "{c:?} round-tripped to {back:?}"
            );
        }
        let set = harmonies((255, 0, 0));
        assert_eq!(set.len(), 7);
        assert_eq!(set[0].0, "complementary");
        // Complement of pure red is cyan.
        assert_eq!(set[0].1, (0, 255, 255));
        let names: Vec<&str> = set.iter().map(|(n, _)| n.as_str()).collect();
        assert!(names.contains(&"triadic+120"));
        assert!(names.contains(&"split-complementary+210"));
    }

    #[test]
    fn blindness_simulation_collapses_red_green() {
        let red = (220, 30, 30);
        let green = (30, 180, 30);
        let normal = distinguishable(red, green, "none");
        let deuteranopia = distinguishable(red, green, "deuteranopia");
        let protanopia = distinguishable(red, green, "protanopia");
        assert!(
            deuteranopia < normal,
            "deuteranopia {deuteranopia} should be < normal {normal}"
        );
        assert!(protanopia < normal);
        // Achromatopsia output is always gray; unknown kinds pass through.
        let gray = simulate_color_blindness(red, "achromatopsia");
        assert_eq!(gray.0, gray.1);
        assert_eq!(gray.1, gray.2);
        assert_eq!(simulate_color_blindness(red, "bogus"), red);
        // Blue/yellow stays comparatively distinguishable under deuteranopia.
        assert!(
            distinguishable((0, 0, 255), (255, 255, 0), "deuteranopia") > deuteranopia
        );
    }

    #[test]
    fn export_parse_round_trip() {
        let original = tokens();
        let json = export_theme_json("Termed Test", &original);
        assert!(json.contains("\"name\": \"Termed Test\""));
        assert!(json.contains("\"type\": \"dark\""));
        let mut parsed = parse_theme_json(&json).unwrap();
        parsed.sort();
        let mut expected = original.clone();
        expected.sort();
        assert_eq!(parsed, expected);

        // Flat token map with metadata is accepted too.
        let flat = r##"{"name":"Flat","accent":"#007acc","fg":"#fff"}"##;
        let parsed = parse_theme_json(flat).unwrap();
        assert_eq!(parsed.len(), 2);
        assert!(parsed.contains(&("accent".to_string(), (0, 122, 204))));

        // Invalid colors and shapes are errors, not panics.
        assert!(parse_theme_json(r#"{"colors":{"x":"nope"}}"#).is_err());
        assert!(parse_theme_json("[1,2]").is_err());
        assert!(parse_theme_json("not json").is_err());
    }

    #[test]
    fn css_variables_are_sanitized() {
        let css = export_css_variables(&tokens());
        assert!(css.starts_with(":root {\n"));
        assert!(css.contains("--editor-background: #1e1e1e;"));
        assert!(css.contains("--accent: #007acc;"));
        let weird = export_css_variables(&[("9 Lives!".to_string(), (1, 2, 3))]);
        assert!(weird.contains("--c-9-lives: #010203;"));
    }

    #[test]
    fn best_text_and_mix_helpers() {
        assert_eq!(best_text_on((0, 0, 0)), (255, 255, 255));
        assert_eq!(best_text_on((255, 255, 255)), (0, 0, 0));
        assert!(is_dark((30, 30, 30)));
        assert!(!is_dark((240, 240, 240)));
        assert_eq!(mix((0, 0, 0), (255, 255, 255), 0.0), (0, 0, 0));
        assert_eq!(mix((0, 0, 0), (255, 255, 255), 1.0), (255, 255, 255));
    }
}
