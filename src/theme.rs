//! Themes: a syntect syntax theme paired with a UI palette for the editor chrome.
//!
//! The flagship theme reproduces the Visual Studio 2022 dark C# editor colors;
//! the rest come from the curated `two-face` (bat) collection, with UI chrome
//! derived from each theme's own editor settings.

use std::str::FromStr;

use ratatui::style::Color;
use syntect::highlighting::{
    Color as SColor, FontStyle, ScopeSelectors, StyleModifier, Theme, ThemeItem, ThemeSettings,
};
use two_face::theme::EmbeddedThemeName;

/// Colors for everything that is not syntax: gutters, tabs, panels, popups.
#[derive(Clone, Debug)]
pub struct Palette {
    pub bg: Color,
    pub fg: Color,
    pub gutter_fg: Color,
    pub gutter_fg_active: Color,
    pub line_highlight: Color,
    pub selection: Color,
    pub word_highlight: Color,
    pub find_match: Color,
    pub find_match_current: Color,
    pub bracket_match: Color,
    pub indent_guide: Color,
    pub indent_guide_active: Color,
    pub whitespace: Color,
    pub sidebar_bg: Color,
    pub sidebar_fg: Color,
    pub sidebar_dim: Color,
    pub sidebar_selected: Color,
    pub titlebar_bg: Color,
    pub tabbar_bg: Color,
    pub tab_active_bg: Color,
    pub tab_inactive_bg: Color,
    pub tab_active_fg: Color,
    pub tab_inactive_fg: Color,
    pub accent: Color,
    pub accent_fg: Color,
    pub status_bg: Color,
    pub status_fg: Color,
    pub border: Color,
    pub popup_bg: Color,
    pub popup_fg: Color,
    pub popup_dim: Color,
    pub popup_selected: Color,
    pub match_fg: Color,
    pub input_bg: Color,
    pub minimap_viewport: Color,
    pub scrollbar_track: Color,
    pub scrollbar_thumb: Color,
    pub diff_added: Color,
    pub diff_modified: Color,
    pub diff_deleted: Color,
    pub brackets: [Color; 3],
    pub error: Color,
    pub warning: Color,
    pub success: Color,
    pub logo: [Color; 2],
}

pub struct ThemeEntry {
    pub name: String,
    pub syntax: Theme,
    pub palette: Palette,
}

pub fn theme_names() -> Vec<&'static str> {
    let mut v = vec![
        "Visual Studio Dark",
        "Termed Neon",
        "Termed Studio",
        "High Contrast",
    ];
    v.extend(EMBEDDED.iter().map(|(n, _)| *n));
    v
}

const EMBEDDED: &[(&str, EmbeddedThemeName)] = &[
    ("Dracula", EmbeddedThemeName::Dracula),
    ("Catppuccin Mocha", EmbeddedThemeName::CatppuccinMocha),
    ("One Half Dark", EmbeddedThemeName::OneHalfDark),
    ("Two Dark", EmbeddedThemeName::TwoDark),
    ("Nord", EmbeddedThemeName::Nord),
    ("Monokai Extended", EmbeddedThemeName::MonokaiExtended),
    ("Gruvbox Dark", EmbeddedThemeName::GruvboxDark),
    ("Solarized Dark", EmbeddedThemeName::SolarizedDark),
    ("Sublime Snazzy", EmbeddedThemeName::SublimeSnazzy),
    ("1337", EmbeddedThemeName::Leet),
    ("Catppuccin Latte", EmbeddedThemeName::CatppuccinLatte),
    ("GitHub Light", EmbeddedThemeName::Github),
];

pub fn load(name: &str) -> Option<ThemeEntry> {
    let lower = name.to_lowercase();
    if lower == "visual studio dark" || lower == "vs" || lower == "vs-dark" {
        return Some(visual_studio_dark());
    }
    if lower == "termed studio" || lower == "studio" {
        return Some(termed_studio());
    }
    if lower == "high contrast" || lower == "hc" {
        return Some(high_contrast());
    }
    if lower == "termed neon" || lower == "neon" {
        return Some(termed_neon());
    }
    let (n, embedded) = EMBEDDED.iter().find(|(n, _)| n.to_lowercase() == lower)?;
    let set = two_face::theme::extra();
    let syntax = set.get(*embedded).clone();
    let palette = derive_palette(&syntax);
    Some(ThemeEntry {
        name: n.to_string(),
        syntax,
        palette,
    })
}

// ------------------------------------------------------------------ helpers

pub fn hex(s: &str) -> Color {
    let (r, g, b) = hex_rgb(s);
    Color::Rgb(r, g, b)
}

fn hex_rgb(s: &str) -> (u8, u8, u8) {
    // Parse bytes rather than slicing at arbitrary UTF-8 offsets. Theme and
    // icon strings are data too: malformed or non-ASCII input must not panic
    // the editor while it is deriving a palette.
    let s = s.trim().trim_start_matches('#');
    let digits = s.as_bytes();
    let nibble = |byte: u8| -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    };
    let pair = |offset: usize| -> Option<u8> {
        let high = nibble(*digits.get(offset)?)?;
        let low = nibble(*digits.get(offset + 1)?)?;
        Some((high << 4) | low)
    };
    let parse = || -> Option<(u8, u8, u8)> {
        match digits.len() {
            3 => {
                let r = nibble(digits[0])?;
                let g = nibble(digits[1])?;
                let b = nibble(digits[2])?;
                Some(((r << 4) | r, (g << 4) | g, (b << 4) | b))
            }
            6 | 8 => Some((pair(0)?, pair(2)?, pair(4)?)),
            _ => None,
        }
    };
    parse().unwrap_or((0, 0, 0))
}

fn shex(s: &str) -> SColor {
    let (r, g, b) = hex_rgb(s);
    SColor { r, g, b, a: 0xff }
}

pub fn rgb(c: Color) -> (u8, u8, u8) {
    match c {
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Black => (0, 0, 0),
        Color::White => (255, 255, 255),
        _ => (128, 128, 128),
    }
}

/// Linear blend: `t` = 0 gives `a`, 1 gives `b`.
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let (ar, ag, ab) = rgb(a);
    let (br, bg, bb) = rgb(b);
    let l = |x: u8, y: u8| {
        (x as f32 + (y as f32 - x as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color::Rgb(l(ar, br), l(ag, bg), l(ab, bb))
}

pub fn luminance(c: Color) -> f32 {
    let (r, g, b) = rgb(c);
    (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0
}

/// Convert a syntect color (possibly translucent) to an opaque color over `bg`.
pub fn from_syntect(c: SColor, bg: Color) -> Color {
    let base = Color::Rgb(c.r, c.g, c.b);
    if c.a == 0xff {
        base
    } else {
        mix(bg, base, c.a as f32 / 255.0)
    }
}

fn rule(selectors: &str, fg: &str, style: Option<FontStyle>) -> ThemeItem {
    ThemeItem {
        scope: ScopeSelectors::from_str(selectors).expect("valid scope selector"),
        style: StyleModifier {
            foreground: Some(shex(fg)),
            background: None,
            font_style: style,
        },
    }
}

fn settings(bg: &str, fg: &str, line: &str, sel: &str, caret: &str) -> ThemeSettings {
    ThemeSettings {
        foreground: Some(shex(fg)),
        background: Some(shex(bg)),
        caret: Some(shex(caret)),
        line_highlight: Some(shex(line)),
        selection: Some(shex(sel)),
        ..ThemeSettings::default()
    }
}

// ------------------------------------------------------------ built-in themes

/// Visual Studio 2022 "Dark" C# editor colors, mapped onto TextMate scopes so
/// that every language gets the same look.
fn visual_studio_dark() -> ThemeEntry {
    let b = Some(FontStyle::BOLD);
    let i = Some(FontStyle::ITALIC);
    let scopes = vec![
        rule("comment, punctuation.definition.comment", "#57A64A", None),
        rule(
            "comment.block.documentation, comment.line.documentation",
            "#608B4E",
            None,
        ),
        rule(
            "string, punctuation.definition.string, string.quoted",
            "#D69D85",
            None,
        ),
        rule("string.regexp", "#D16969", None),
        rule(
            "constant.character.escape, constant.character",
            "#E8C9BB",
            None,
        ),
        rule("constant.numeric", "#B5CEA8", None),
        rule("constant.language, variable.language", "#569CD6", None),
        rule(
            "constant.other, variable.other.constant, entity.name.constant",
            "#4FC1FF",
            None,
        ),
        rule(
            "keyword, storage, storage.type, storage.modifier, keyword.other",
            "#569CD6",
            None,
        ),
        rule(
            "keyword.control, keyword.control.flow, keyword.control.conditional, keyword.control.loop, keyword.control.import, keyword.control.return",
            "#D8A0DF",
            None,
        ),
        rule(
            "keyword.operator, punctuation.separator, punctuation.terminator, punctuation.accessor",
            "#B4B4B4",
            None,
        ),
        rule(
            "keyword.operator.new, keyword.operator.word, keyword.operator.logical.python, keyword.operator.expression, keyword.operator.sizeof, keyword.operator.typeof",
            "#569CD6",
            None,
        ),
        rule(
            "entity.name.type, entity.name.class, entity.name.struct, entity.name.enum, entity.name.interface, entity.name.trait, entity.other.inherited-class, support.type, support.class, storage.type.class.cs, meta.type",
            "#4EC9B0",
            None,
        ),
        rule(
            "entity.name.type.interface, entity.name.interface",
            "#B8D7A3",
            None,
        ),
        rule(
            "entity.name.namespace, entity.name.module, meta.path entity.name",
            "#DCDCDC",
            None,
        ),
        rule(
            "entity.name.function, support.function, meta.function-call entity.name, variable.function",
            "#DCDCAA",
            None,
        ),
        rule(
            "variable.parameter, meta.parameter variable",
            "#9CDCFE",
            None,
        ),
        rule(
            "variable, variable.other.readwrite, variable.other.member, meta.property",
            "#DADADA",
            None,
        ),
        rule(
            "variable.other.property, variable.other.object.property, support.variable.property",
            "#DADADA",
            None,
        ),
        rule(
            "entity.name.tag, punctuation.definition.tag",
            "#569CD6",
            None,
        ),
        rule("entity.other.attribute-name", "#92CAF4", None),
        rule(
            "support.type.property-name, meta.mapping.key string, entity.name.tag.yaml",
            "#9CDCFE",
            None,
        ),
        rule(
            "entity.name.label, entity.name.lifetime, storage.modifier.lifetime",
            "#C8C8C8",
            None,
        ),
        rule(
            "meta.preprocessor, keyword.preprocessor, keyword.control.directive, meta.attribute, meta.annotation",
            "#9B9B9B",
            None,
        ),
        rule(
            "entity.name.function.macro, support.function.macro, entity.name.macro",
            "#BEB7FF",
            None,
        ),
        rule("markup.heading, markup.heading entity.name", "#569CD6", b),
        rule("markup.bold", "#D4D4D4", b),
        rule("markup.italic", "#D4D4D4", i),
        rule("markup.inline.raw, markup.raw", "#D69D85", None),
        rule("markup.underline.link, markup.link", "#4EC9B0", None),
        rule("markup.inserted", "#B5CEA8", None),
        rule("markup.deleted", "#D16969", None),
        rule("markup.changed", "#569CD6", None),
        rule("invalid, invalid.illegal", "#F44747", None),
    ];
    let syntax = Theme {
        name: Some("Visual Studio Dark".into()),
        author: Some("termed".into()),
        settings: settings("#1E1E1E", "#DCDCDC", "#2A2A2A", "#264F78", "#DCDCDC"),
        scopes,
    };
    let palette = Palette {
        bg: hex("#1E1E1E"),
        fg: hex("#DCDCDC"),
        gutter_fg: hex("#2B91AF"),
        gutter_fg_active: hex("#CFE6F0"),
        line_highlight: hex("#262628"),
        selection: hex("#264F78"),
        word_highlight: hex("#343A40"),
        find_match: hex("#653306"),
        find_match_current: hex("#9E6A03"),
        bracket_match: hex("#0E4A2D"),
        indent_guide: hex("#353535"),
        indent_guide_active: hex("#6E6E6E"),
        whitespace: hex("#4A4A4A"),
        sidebar_bg: hex("#252526"),
        sidebar_fg: hex("#CCCCCC"),
        sidebar_dim: hex("#8B8B8B"),
        sidebar_selected: hex("#094771"),
        titlebar_bg: hex("#1A1A1C"),
        tabbar_bg: hex("#2D2D30"),
        tab_active_bg: hex("#1E1E1E"),
        tab_inactive_bg: hex("#2D2D30"),
        tab_active_fg: hex("#FFFFFF"),
        tab_inactive_fg: hex("#969696"),
        accent: hex("#007ACC"),
        accent_fg: hex("#FFFFFF"),
        status_bg: hex("#007ACC"),
        status_fg: hex("#FFFFFF"),
        border: hex("#3F3F46"),
        popup_bg: hex("#252526"),
        popup_fg: hex("#CCCCCC"),
        popup_dim: hex("#8B8B8B"),
        popup_selected: hex("#04395E"),
        match_fg: hex("#2AAAFF"),
        input_bg: hex("#3C3C3C"),
        minimap_viewport: hex("#2E2E30"),
        scrollbar_track: hex("#1E1E1E"),
        scrollbar_thumb: hex("#4E4E52"),
        diff_added: hex("#57AB5A"),
        diff_modified: hex("#1B81A8"),
        diff_deleted: hex("#C74E39"),
        brackets: [hex("#FFD700"), hex("#DA70D6"), hex("#179FFF")],
        error: hex("#F14C4C"),
        warning: hex("#CCA700"),
        success: hex("#89D185"),
        logo: [hex("#00C8FF"), hex("#B04CFF")],
    };
    ThemeEntry {
        name: "Visual Studio Dark".into(),
        syntax,
        palette,
    }
}

/// Restrained layered surfaces, readable secondary text and a single cool
/// accent. Opt-in: existing themes and user preferences are left unchanged.
fn termed_studio() -> ThemeEntry {
    let mut theme = visual_studio_dark();
    theme.name = "Termed Studio".into();
    theme.syntax.name = Some("Termed Studio".into());
    theme.syntax.settings = settings("#111722", "#DFE7F3", "#1B2536", "#34466B", "#B4C3FF");
    let p = &mut theme.palette;
    p.bg = hex("#111722");
    p.fg = hex("#DFE7F3");
    p.titlebar_bg = hex("#0D121C");
    p.sidebar_bg = hex("#171F2D");
    p.sidebar_fg = p.fg;
    p.sidebar_dim = hex("#A7B4C9");
    p.sidebar_selected = hex("#2C3C5C");
    p.tabbar_bg = hex("#0D121C");
    p.tab_inactive_bg = p.tabbar_bg;
    p.tab_active_bg = p.bg;
    p.tab_inactive_fg = p.sidebar_dim;
    p.tab_active_fg = hex("#F1F5FF");
    p.line_highlight = hex("#1B2536");
    p.selection = hex("#34466B");
    p.accent = hex("#A7BAFF");
    p.accent_fg = hex("#101827");
    p.status_bg = hex("#1C2940");
    p.status_fg = p.fg;
    p.border = hex("#394A66");
    p.popup_bg = hex("#1B2536");
    p.popup_fg = p.fg;
    p.popup_dim = p.sidebar_dim;
    p.popup_selected = hex("#34466B");
    p.input_bg = hex("#27344B");
    p.match_fg = hex("#BCD3FF");
    p.gutter_fg = hex("#7D8CA4");
    p.gutter_fg_active = p.fg;
    p.indent_guide = hex("#2B374D");
    p.indent_guide_active = hex("#8C9CB5");
    p.whitespace = hex("#7D8CA4");
    p.scrollbar_track = p.bg;
    p.scrollbar_thumb = hex("#607190");
    p.minimap_viewport = hex("#27344B");
    p.warning = hex("#F5CE8A");
    p.error = hex("#FF9B9B");
    p.success = hex("#9AD6BA");
    p.logo = [hex("#9BBEFF"), hex("#C7B5FF")];
    theme
}

/// UE-60: maximum-contrast accessibility theme — pure black background,
/// white primary text, saturated accents, bright selection/find/bracket
/// markers. Syntax scopes keep the Visual Studio hues (already distinct);
/// chrome is pushed to the extremes.
fn high_contrast() -> ThemeEntry {
    let mut theme = visual_studio_dark();
    theme.name = "High Contrast".into();
    theme.syntax.name = Some("High Contrast".into());
    theme.syntax.settings = settings("#000000", "#FFFFFF", "#1A1A1A", "#005A9E", "#FFFF00");
    let p = &mut theme.palette;
    p.bg = hex("#000000");
    p.fg = hex("#FFFFFF");
    p.gutter_fg = hex("#C8C8C8");
    p.gutter_fg_active = hex("#FFFF00");
    p.line_highlight = hex("#1A1A1A");
    p.selection = hex("#005A9E");
    p.word_highlight = hex("#264F78");
    p.find_match = hex("#6E5A00");
    p.find_match_current = hex("#FFFF00");
    p.bracket_match = hex("#FFFF00");
    p.indent_guide = hex("#5A5A5A");
    p.indent_guide_active = hex("#FFFFFF");
    p.whitespace = hex("#A8A8A8");
    p.sidebar_bg = hex("#000000");
    p.sidebar_fg = hex("#FFFFFF");
    p.sidebar_dim = hex("#D8D8D8");
    p.sidebar_selected = hex("#005A9E");
    p.titlebar_bg = hex("#000000");
    p.tabbar_bg = hex("#000000");
    p.tab_active_bg = hex("#1A1A1A");
    p.tab_inactive_bg = hex("#000000");
    p.tab_active_fg = hex("#FFFF00");
    p.tab_inactive_fg = hex("#D8D8D8");
    p.accent = hex("#FFFF00");
    p.accent_fg = hex("#000000");
    p.status_bg = hex("#005A9E");
    p.status_fg = hex("#FFFFFF");
    p.border = hex("#FFFFFF");
    p.popup_bg = hex("#000000");
    p.popup_fg = hex("#FFFFFF");
    p.popup_dim = hex("#D8D8D8");
    p.popup_selected = hex("#005A9E");
    p.match_fg = hex("#FFFF00");
    p.input_bg = hex("#1A1A1A");
    p.minimap_viewport = hex("#3A3A3A");
    p.scrollbar_track = hex("#000000");
    p.scrollbar_thumb = hex("#FFFFFF");
    p.diff_added = hex("#00FF7F");
    p.diff_modified = hex("#00E5FF");
    p.diff_deleted = hex("#FF5555");
    p.brackets = [hex("#FFFF00"), hex("#FF00FF"), hex("#00FFFF")];
    p.error = hex("#FF5555");
    p.warning = hex("#FFFF00");
    p.success = hex("#00FF7F");
    p.logo = [hex("#FFFF00"), hex("#00FFFF")];
    theme
}

/// A high-contrast "terminal hacker" theme: deep black, phosphor greens and cyans.
fn termed_neon() -> ThemeEntry {
    let i = Some(FontStyle::ITALIC);
    let b = Some(FontStyle::BOLD);
    let scopes = vec![
        rule("comment, punctuation.definition.comment", "#3D6B4F", i),
        rule("string, punctuation.definition.string", "#FFE66D", None),
        rule("constant.character.escape, string.regexp", "#FF9E64", None),
        rule("constant.numeric, constant.language", "#FF6AC1", None),
        rule("constant.other, variable.other.constant", "#FF6AC1", None),
        rule(
            "keyword, storage, storage.type, storage.modifier",
            "#00FF9C",
            None,
        ),
        rule("keyword.control", "#00FF9C", b),
        rule("keyword.operator, punctuation", "#7FDBCA", None),
        rule(
            "entity.name.type, entity.name.class, support.type, support.class, entity.other.inherited-class",
            "#00D9FF",
            None,
        ),
        rule(
            "entity.name.function, support.function, variable.function",
            "#C792EA",
            None,
        ),
        rule("variable.parameter", "#FFB86C", i),
        rule("variable, meta.property", "#D6FFE6", None),
        rule("variable.language", "#00FF9C", i),
        rule("entity.name.tag", "#00FF9C", None),
        rule(
            "entity.other.attribute-name, support.type.property-name",
            "#00D9FF",
            None,
        ),
        rule(
            "meta.preprocessor, meta.attribute, meta.annotation",
            "#5F8F7A",
            None,
        ),
        rule("markup.heading", "#00FF9C", b),
        rule("invalid", "#FF3860", None),
    ];
    let syntax = Theme {
        name: Some("Termed Neon".into()),
        author: Some("termed".into()),
        settings: settings("#0A0E0D", "#C8F7DC", "#0F1A16", "#11403A", "#00FF9C"),
        scopes,
    };
    let palette = Palette {
        bg: hex("#0A0E0D"),
        fg: hex("#C8F7DC"),
        gutter_fg: hex("#2C5A47"),
        gutter_fg_active: hex("#00FF9C"),
        line_highlight: hex("#0F1A16"),
        selection: hex("#11403A"),
        word_highlight: hex("#16302A"),
        find_match: hex("#4A3A00"),
        find_match_current: hex("#8A6A00"),
        bracket_match: hex("#1D4D3A"),
        indent_guide: hex("#15261F"),
        indent_guide_active: hex("#2E6B52"),
        whitespace: hex("#1F3A2F"),
        sidebar_bg: hex("#070A09"),
        sidebar_fg: hex("#9FD8B8"),
        sidebar_dim: hex("#4F7A64"),
        sidebar_selected: hex("#0F3B2C"),
        titlebar_bg: hex("#050706"),
        tabbar_bg: hex("#070A09"),
        tab_active_bg: hex("#0A0E0D"),
        tab_inactive_bg: hex("#070A09"),
        tab_active_fg: hex("#00FF9C"),
        tab_inactive_fg: hex("#4F7A64"),
        accent: hex("#00FF9C"),
        accent_fg: hex("#001A0F"),
        status_bg: hex("#00C77A"),
        status_fg: hex("#001A0F"),
        border: hex("#1D3A2E"),
        popup_bg: hex("#0C1311"),
        popup_fg: hex("#C8F7DC"),
        popup_dim: hex("#4F7A64"),
        popup_selected: hex("#123D2E"),
        match_fg: hex("#00FF9C"),
        input_bg: hex("#132420"),
        minimap_viewport: hex("#11201B"),
        scrollbar_track: hex("#0A0E0D"),
        scrollbar_thumb: hex("#1D3A2E"),
        diff_added: hex("#00FF9C"),
        diff_modified: hex("#00D9FF"),
        diff_deleted: hex("#FF3860"),
        brackets: [hex("#FFE66D"), hex("#FF6AC1"), hex("#00D9FF")],
        error: hex("#FF3860"),
        warning: hex("#FFE66D"),
        success: hex("#00FF9C"),
        logo: [hex("#00FF9C"), hex("#00D9FF")],
    };
    ThemeEntry {
        name: "Termed Neon".into(),
        syntax,
        palette,
    }
}

/// Build editor chrome colors from a TextMate theme's own settings.
fn derive_palette(theme: &Theme) -> Palette {
    let s = &theme.settings;
    let bg = s
        .background
        .map(|c| from_syntect(c, Color::Black))
        .unwrap_or(hex("#1E1E1E"));
    let fg = s
        .foreground
        .map(|c| from_syntect(c, bg))
        .unwrap_or(hex("#D4D4D4"));
    let dark = luminance(bg) < 0.5;
    let (shade, lift) = if dark {
        (Color::Black, Color::White)
    } else {
        (Color::White, Color::Black)
    };
    let pick =
        |c: Option<SColor>, fallback: Color| c.map(|c| from_syntect(c, bg)).unwrap_or(fallback);

    let line_highlight = pick(s.line_highlight, mix(bg, lift, 0.05));
    let selection = pick(s.selection, mix(bg, hex("#3399FF"), 0.35));
    // A strong scope color makes a good accent (keywords are usually the signature hue).
    let accent = theme
        .scopes
        .iter()
        .find(|item| format!("{:?}", item.scope).contains("keyword"))
        .and_then(|item| item.style.foreground)
        .map(|c| from_syntect(c, bg))
        .unwrap_or(hex("#007ACC"));
    let accent_fg = if luminance(accent) > 0.55 {
        mix(bg, Color::Black, 0.6)
    } else {
        Color::White
    };
    let sidebar_bg = mix(bg, shade, if dark { 0.18 } else { 0.03 });
    let gutter_fg = pick(s.gutter_foreground, mix(bg, fg, 0.35));

    Palette {
        bg,
        fg,
        gutter_fg,
        gutter_fg_active: mix(fg, lift, 0.2),
        line_highlight,
        selection,
        word_highlight: mix(bg, selection, 0.45),
        find_match: mix(bg, hex("#D18616"), 0.35),
        find_match_current: mix(bg, hex("#D18616"), 0.7),
        bracket_match: mix(bg, hex("#3FB950"), 0.3),
        indent_guide: mix(bg, fg, 0.1),
        indent_guide_active: mix(bg, fg, 0.35),
        whitespace: mix(bg, fg, 0.22),
        sidebar_bg,
        sidebar_fg: mix(fg, sidebar_bg, 0.1),
        sidebar_dim: mix(fg, sidebar_bg, 0.45),
        sidebar_selected: mix(sidebar_bg, accent, 0.3),
        titlebar_bg: mix(bg, shade, if dark { 0.3 } else { 0.06 }),
        tabbar_bg: sidebar_bg,
        tab_active_bg: bg,
        tab_inactive_bg: sidebar_bg,
        tab_active_fg: mix(fg, lift, 0.3),
        tab_inactive_fg: mix(fg, sidebar_bg, 0.45),
        accent,
        accent_fg,
        status_bg: accent,
        status_fg: accent_fg,
        border: mix(bg, fg, 0.18),
        popup_bg: sidebar_bg,
        popup_fg: fg,
        popup_dim: mix(fg, sidebar_bg, 0.45),
        popup_selected: mix(sidebar_bg, accent, 0.28),
        match_fg: accent,
        input_bg: mix(bg, lift, 0.08),
        minimap_viewport: mix(bg, lift, 0.07),
        scrollbar_track: bg,
        scrollbar_thumb: mix(bg, fg, 0.22),
        diff_added: hex("#57AB5A"),
        diff_modified: hex("#1B81A8"),
        diff_deleted: hex("#C74E39"),
        brackets: if dark {
            [hex("#FFD700"), hex("#DA70D6"), hex("#179FFF")]
        } else {
            [hex("#0431FA"), hex("#319331"), hex("#7B3814")]
        },
        error: hex("#F14C4C"),
        warning: hex("#CCA700"),
        success: hex("#89D185"),
        logo: [accent, mix(accent, hex("#B04CFF"), 0.7)],
    }
}

// ------------------------------------------------- contributed token colors
//
// UE-348 (round 40): a contributed VS Code theme's `tokenColors` were
// parsed (core::extensions::ContributedThemeColors::token_foregrounds)
// but only its workbench `colors{}` were painted. The functions below
// map those scope foregrounds onto the editor's syntax theme so token
// colors actually paint, and expose the same mapping as a flat
// [`TokenPalette`] for surfaces that color tokens by class instead of
// running syntect scopes.

/// Editor token classes colored from a contributed theme's scopes.
/// Every field is `None` when the theme declares no matching scope, so
/// callers keep their current color instead of inventing one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TokenPalette {
    pub foreground: Option<Color>,
    pub comment: Option<Color>,
    pub string: Option<Color>,
    pub keyword: Option<Color>,
    pub number: Option<Color>,
    pub function: Option<Color>,
    pub type_name: Option<Color>,
    pub variable: Option<Color>,
    pub constant: Option<Color>,
    pub operator: Option<Color>,
    pub punctuation: Option<Color>,
    pub invalid: Option<Color>,
}

/// Scope candidates per token class, most specific first. Mirrors the
/// scope groups the built-in themes paint (see `visual_studio_dark`).
const TOKEN_CLASS_SCOPES: &[(&str, &[&str])] = &[
    ("foreground", &["*", "foreground"]),
    ("comment", &["comment", "punctuation.definition.comment"]),
    ("string", &["string", "string.quoted"]),
    (
        "keyword",
        &["keyword.control", "keyword", "storage.type", "storage"],
    ),
    ("number", &["constant.numeric", "constant"]),
    (
        "function",
        &["entity.name.function", "support.function", "meta.function"],
    ),
    (
        "type_name",
        &[
            "entity.name.type",
            "entity.name.class",
            "support.type",
            "support.class",
        ],
    ),
    ("variable", &["variable", "variable.other"]),
    (
        "constant",
        &["constant.language", "variable.other.constant", "constant"],
    ),
    ("operator", &["keyword.operator", "keyword"]),
    ("punctuation", &["punctuation", "meta.brace"]),
    ("invalid", &["invalid", "invalid.illegal"]),
];

/// Foreground for `scope` from a token-foreground map: exact match,
/// then progressively shorter dotted prefixes, then the scopeless
/// default under `"*"` — the same fallback
/// `ContributedThemeColors::token_foreground` documents, applied here
/// to the plain map so this module needs no extensions dependency.
fn scope_foreground<'a>(
    token_foregrounds: &'a std::collections::BTreeMap<String, String>,
    scope: &str,
) -> Option<&'a str> {
    let mut candidate = scope.trim();
    loop {
        if let Some(hex) = token_foregrounds.get(candidate) {
            return Some(hex.as_str());
        }
        match candidate.rfind('.') {
            Some(dot) if dot > 0 => candidate = &candidate[..dot],
            _ => break,
        }
    }
    token_foregrounds.get("*").map(String::as_str)
}

/// Map a contributed theme's token foregrounds (scope/rule name ->
/// normalized hex, as parsed by `core::extensions`) onto token
/// classes. Alpha in `#rrggbbaa` is composited over `bg` so the
/// result is always an opaque paintable color.
pub fn token_palette(
    token_foregrounds: &std::collections::BTreeMap<String, String>,
    bg: Color,
) -> TokenPalette {
    let pick = |class: &str| -> Option<Color> {
        let (_, scopes) = TOKEN_CLASS_SCOPES.iter().find(|(name, _)| *name == class)?;
        scopes
            .iter()
            .find_map(|scope| scope_foreground(token_foregrounds, scope))
            .map(|hex_value| {
                let digits = hex_value.trim().trim_start_matches('#');
                let alpha = if digits.len() == 8 {
                    u8::from_str_radix(&digits[6..8], 16).unwrap_or(0xff)
                } else {
                    0xff
                };
                from_syntect(
                    SColor {
                        r: hex_rgb(hex_value).0,
                        g: hex_rgb(hex_value).1,
                        b: hex_rgb(hex_value).2,
                        a: alpha,
                    },
                    bg,
                )
            })
    };
    TokenPalette {
        foreground: pick("foreground"),
        comment: pick("comment"),
        string: pick("string"),
        keyword: pick("keyword"),
        number: pick("number"),
        function: pick("function"),
        type_name: pick("type_name"),
        variable: pick("variable"),
        constant: pick("constant"),
        operator: pick("operator"),
        punctuation: pick("punctuation"),
        invalid: pick("invalid"),
    }
}

/// True when `key` looks like a TextMate scope (dotted lowercase
/// segments) rather than a token rule *name* (`"Comment"`,
/// `"Keyword Control"`), which syntect selectors cannot express.
fn is_scope_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_'))
        && key.chars().next().is_some_and(|c| c.is_ascii_lowercase())
}

/// Paint a contributed theme's token colors onto `entry`'s syntax
/// theme: every scope-keyed foreground becomes (or replaces) a
/// syntect scope rule, and the scopeless `"*"` default becomes the
/// theme foreground. Rule-name keys and unparseable selectors are
/// skipped. Returns how many token colors were applied, so the caller
/// can report syntax colors alongside the workbench count. The
/// workbench palette is untouched — callers apply that separately.
pub fn apply_token_colors(
    entry: &mut ThemeEntry,
    token_foregrounds: &std::collections::BTreeMap<String, String>,
) -> usize {
    let mut applied = 0usize;
    for (key, hex_value) in token_foregrounds {
        let (r, g, b) = hex_rgb(hex_value);
        let digits = hex_value.trim().trim_start_matches('#');
        let alpha = if digits.len() == 8 {
            u8::from_str_radix(&digits[6..8], 16).unwrap_or(0xff)
        } else {
            0xff
        };
        let color = SColor { r, g, b, a: alpha };
        if key == "*" {
            entry.syntax.settings.foreground = Some(color);
            applied += 1;
            continue;
        }
        if !is_scope_key(key) {
            continue;
        }
        let Ok(selectors) = ScopeSelectors::from_str(key) else {
            continue;
        };
        // Replace any existing rule for the identical selector so the
        // contributed color wins deterministically instead of depending
        // on syntect's specificity tie-breaking.
        entry.syntax.scopes.retain(|item| item.scope != selectors);
        entry.syntax.scopes.push(ThemeItem {
            scope: selectors,
            style: StyleModifier {
                foreground: Some(color),
                background: None,
                font_style: None,
            },
        });
        applied += 1;
    }
    applied
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_hex_colors_fall_back_without_panicking() {
        assert_eq!(hex_rgb("#fff"), (255, 255, 255));
        assert_eq!(hex_rgb("  #12abEF80 "), (0x12, 0xab, 0xef));
        assert_eq!(hex_rgb("#12"), (0, 0, 0));
        assert_eq!(hex_rgb("#gg0000"), (0, 0, 0));
        assert_eq!(hex_rgb("é12345"), (0, 0, 0));
        assert_eq!(hex("#00ff00"), ratatui::style::Color::Rgb(0, 255, 0));
    }

    #[test]
    fn token_palette_maps_scopes_with_prefix_fallback() {
        let mut map = std::collections::BTreeMap::new();
        map.insert("*".to_string(), "#d4d4d4".to_string());
        map.insert("comment".to_string(), "#6a9955".to_string());
        map.insert("keyword.control".to_string(), "#c586c0".to_string());
        map.insert("string".to_string(), "#ce9178".to_string());
        map.insert("entity.name.function".to_string(), "#dcdcaa".to_string());
        let palette = token_palette(&map, hex("#1e1e1e"));
        assert_eq!(palette.foreground, Some(hex("#d4d4d4")));
        assert_eq!(palette.comment, Some(hex("#6a9955")));
        assert_eq!(palette.string, Some(hex("#ce9178")));
        assert_eq!(palette.function, Some(hex("#dcdcaa")));
        // `keyword` falls back through `keyword.control` candidate and
        // the dotted-prefix walk; undeclared classes keep the `*`
        // default rather than inventing a color.
        assert_eq!(palette.keyword, Some(hex("#c586c0")));
        assert_eq!(palette.number, Some(hex("#d4d4d4")));
        // Empty map: every class stays unset.
        assert_eq!(
            token_palette(&Default::default(), hex("#000000")),
            TokenPalette::default()
        );
    }

    #[test]
    fn apply_token_colors_paints_scopes_and_skips_rule_names() {
        let mut entry = load("Visual Studio Dark").unwrap();
        let before = entry.syntax.scopes.len();
        let mut map = std::collections::BTreeMap::new();
        map.insert("*".to_string(), "#eeeeee".to_string());
        map.insert("comment".to_string(), "#ff0000".to_string());
        map.insert("keyword.control.rust".to_string(), "#00ff0080".to_string());
        // Rule name, not a scope: skipped, not a parse error.
        map.insert("Comment".to_string(), "#0000ff".to_string());
        let applied = apply_token_colors(&mut entry, &map);
        assert_eq!(applied, 3);
        assert_eq!(
            entry.syntax.settings.foreground,
            Some(SColor {
                r: 0xee,
                g: 0xee,
                b: 0xee,
                a: 0xff
            })
        );
        // The exact `comment, punctuation...` built-in rule is a
        // different selector, so both rules exist; the contributed
        // single-scope rule is present with its color and alpha.
        assert!(entry.syntax.scopes.len() > before);
        let rust_kw = entry
            .syntax
            .scopes
            .iter()
            .find(|item| item.scope == ScopeSelectors::from_str("keyword.control.rust").unwrap())
            .expect("contributed scope rule painted");
        assert_eq!(
            rust_kw.style.foreground,
            Some(SColor {
                r: 0,
                g: 0xff,
                b: 0,
                a: 0x80
            })
        );
        // Re-applying replaces instead of duplicating.
        let count = entry.syntax.scopes.len();
        assert_eq!(apply_token_colors(&mut entry, &map), 3);
        assert_eq!(entry.syntax.scopes.len(), count);
    }

    #[test]
    fn every_theme_loads() {
        for name in theme_names() {
            let t = load(name).unwrap_or_else(|| panic!("theme {name} failed to load"));
            assert_eq!(t.name, name);
        }
    }
}
