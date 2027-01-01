use super::*;

/// LaTeX-style icon names understood by the chat renderer, mapped
/// to their Unicode glyphs. `$\rightarrow$` (or bare `\rightarrow`)
/// renders as →. Unknown names stay literal, so currency ($5),
/// paths, and escape sequences are never mangled.
pub(super) fn icon_glyph(name: &str) -> Option<&'static str> {
    Some(match name {
        // Arrows
        "leftarrow" => "←",
        "rightarrow" => "→",
        "uparrow" => "↑",
        "downarrow" => "↓",
        "leftrightarrow" => "↔",
        "Leftarrow" => "⇐",
        "Rightarrow" => "⇒",
        "Uparrow" => "⇑",
        "Downarrow" => "⇓",
        "Leftrightarrow" => "⇔",
        "longleftarrow" => "⟵",
        "longrightarrow" => "⟶",
        "Longleftarrow" => "⟸",
        "Longrightarrow" => "⟹",
        "mapsto" => "↦",
        "Mapsto" => "⟼",
        "hookleftarrow" => "↩",
        "hookrightarrow" => "↪",
        "twoheadleftarrow" => "↢",
        "twoheadrightarrow" => "↠",
        "leftarrowtail" => "↢",
        "rightarrowtail" => "↣",
        "nearrow" => "↗",
        "nwarrow" => "↖",
        "searrow" => "↘",
        "swarrow" => "↙",
        "curvearrowleft" => "↶",
        "curvearrowright" => "↷",
        "updownarrow" => "↕",
        "Updownarrow" => "⇕",
        "leadsto" => "⇝",
        "rightsquigarrow" => "⇝",
        // Operators and relations
        "pm" => "±",
        "mp" => "∓",
        "times" => "×",
        "div" => "÷",
        "cdot" => "·",
        "ast" => "∗",
        "star" => "★",
        "bigstar" => "★",
        "circ" => "∘",
        "bullet" => "•",
        "oplus" => "⊕",
        "otimes" => "⊗",
        "odot" => "⊙",
        "dagger" => "†",
        "ddagger" => "‡",
        "leq" => "≤",
        "geq" => "≥",
        "neq" => "≠",
        "equiv" => "≡",
        "approx" => "≈",
        "sim" => "∼",
        "simeq" => "≃",
        "propto" => "∝",
        "in" => "∈",
        "ni" => "∋",
        "subset" => "⊂",
        "supset" => "⊃",
        "subseteq" => "⊆",
        "supseteq" => "⊇",
        "empty" => "∅",
        "emptyset" => "∅",
        "exists" => "∃",
        "nexists" => "∄",
        "forall" => "∀",
        "neg" => "¬",
        "land" => "∧",
        "lor" => "∨",
        "cap" => "∩",
        "cup" => "∪",
        "therefore" => "∴",
        "because" => "∵",
        // Big operators and misc math
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "oint" => "∮",
        "sqrt" => "√",
        "infty" => "∞",
        "partial" => "∂",
        "nabla" => "∇",
        "aleph" => "ℵ",
        "hbar" => "ℏ",
        "ell" => "ℓ",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "prime" => "′",
        "Prime" => "″",
        "angle" => "∠",
        "triangle" => "△",
        // Greek letters
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "rho" => "ρ",
        "sigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        // Shapes and UI icons
        "heart" => "♥",
        "diamond" => "◆",
        "lozenge" => "◊",
        "square" => "■",
        "blacksquare" => "■",
        "whitecircle" => "○",
        "blackcircle" => "●",
        "circle" => "●",
        "checkmark" => "✓",
        "tick" => "✓",
        "cross" => "✗",
        "ballotbox" => "☐",
        "ballotcheck" => "☑",
        "gear" => "⚙",
        "scissors" => "✂",
        "pencil" => "✎",
        "warning" => "⚠",
        "info" => "ℹ",
        "section" => "§",
        "paragraph" => "¶",
        "degree" => "°",
        "permille" => "‰",
        "copyright" => "©",
        "registered" => "®",
        "trademark" => "™",
        _ => return None,
    })
}

/// Scan an icon escape at `chars[start]`: either the documented
/// `$\name$` form or a bare `\name`. Returns the glyph and the
/// number of chars consumed. Unknown names yield None so the
/// text stays literal.
pub(super) fn icon_at(chars: &[char], start: usize) -> Option<(&'static str, usize)> {
    let mut i = start;
    let wrapped = chars.get(i) == Some(&'$');
    if wrapped {
        i += 1;
    }
    if chars.get(i) != Some(&'\\') {
        return None;
    }
    i += 1;
    let name_start = i;
    while chars.get(i).is_some_and(|c| c.is_ascii_alphabetic()) {
        i += 1;
    }
    if i == name_start {
        return None;
    }
    let name: String = chars[name_start..i].iter().collect();
    let glyph = icon_glyph(&name)?;
    if wrapped {
        if chars.get(i) != Some(&'$') {
            return None;
        }
        i += 1;
    }
    Some((glyph, i - start))
}

/// Expand icon escapes in plain (non-markdown) chat text: user
/// messages, thoughts, notices, and plan items.
pub(super) fn expand_icons_str(text: &str) -> String {
    if !text.contains('$') && !text.contains('\\') {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < chars.len() {
        if (chars[i] == '$' || chars[i] == '\\')
            && let Some((glyph, len)) = icon_at(&chars, i)
        {
            out.push_str(glyph);
            i += len;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}
