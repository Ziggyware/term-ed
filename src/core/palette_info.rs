//! Palette information model (Michael, 2027-01-01: "command palette is
//! too small so i cant read the descriptions. add filters for the
//! palette so i can focus on different aspects of commands. do a much
//! greater job of presenting information in the system").
//!
//! One shared model both surfaces render: every palette row carries a
//! real description plus structured metadata (category, domain, slug,
//! keybinding, usage count, kind, desktop effect, risk), the filter
//! state composes with fuzzy search, and the selected row gets a
//! detail record with related commands. Descriptions are composed
//! deterministically from registry facts (title semantics, category,
//! effect class, binding, usage) — never invented capabilities.

use crate::core::registry::{CommandEntry, DesktopEffect, desktop_effect};

/// Coarse focus area a command belongs to — the palette's primary
/// filter axis. Derived from category + slug, single source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Domain {
    Ai,
    Agents,
    Mcp,
    Editor,
    FilesSearch,
    SourceControl,
    DebugTest,
    DataApi,
    ViewSettings,
    Extensions,
}

impl Domain {
    pub const ALL: [Domain; 10] = [
        Domain::Ai,
        Domain::Agents,
        Domain::Mcp,
        Domain::Editor,
        Domain::FilesSearch,
        Domain::SourceControl,
        Domain::DebugTest,
        Domain::DataApi,
        Domain::ViewSettings,
        Domain::Extensions,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Domain::Ai => "AI",
            Domain::Agents => "Agents/A2A",
            Domain::Mcp => "MCP",
            Domain::Editor => "Editor",
            Domain::FilesSearch => "Files/Search",
            Domain::SourceControl => "Git",
            Domain::DebugTest => "Debug/Test",
            Domain::DataApi => "Data/API",
            Domain::ViewSettings => "View/Settings",
            Domain::Extensions => "Extensions/Remote",
        }
    }

    pub fn next(self) -> Option<Domain> {
        let i = Domain::ALL.iter().position(|d| *d == self)?;
        Domain::ALL.get(i + 1).copied()
    }
}

/// Classify a command into its focus domain. Slug prefixes win over
/// category because AI/Agent/MCP/A2A commands share title prefixes.
pub fn domain_of(category: &str, slug: &str) -> Domain {
    if slug.starts_with("mcp-") || category == "MCP" {
        return Domain::Mcp;
    }
    if slug.starts_with("a2a-") || slug.starts_with("agent-") || category == "Agents" {
        return Domain::Agents;
    }
    if slug.starts_with("ai-") || category == "AI" || category == "Agent" {
        return Domain::Ai;
    }
    match category {
        "Source Control" => Domain::SourceControl,
        "Debug" | "Test" => Domain::DebugTest,
        "Data" | "API" | "Notebook" => Domain::DataApi,
        "File" | "Explorer" | "Search" | "Go" | "Workspace" => Domain::FilesSearch,
        "View" | "Preferences" | "Theme" | "Accessibility" | "Help" | "Image" => {
            Domain::ViewSettings
        }
        "Plugins" | "Skills" | "Extensions" | "Remote" | "Collaboration" => Domain::Extensions,
        _ => Domain::Editor,
    }
}

/// What kind of row this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Builtin,
    /// Invented on the fly from editor context (UE-201..220).
    Invented,
    Plugin,
}

impl RowKind {
    pub fn label(self) -> &'static str {
        match self {
            RowKind::Builtin => "built-in",
            RowKind::Invented => "✦ invented AI",
            RowKind::Plugin => "plugin",
        }
    }
}

/// Structured metadata for one palette row, parallel to the item list.
#[derive(Clone, Debug)]
pub struct RowMeta {
    pub title: String,
    pub description: String,
    pub category: String,
    pub domain: Domain,
    pub slug: String,
    pub keys: String,
    pub usage: u32,
    pub kind: RowKind,
    /// Desktop effect label ("opens panel", "runs in place", …).
    pub effect: &'static str,
    /// Risk/authority label when known (invented AI rows).
    pub risk: String,
    pub contextual: bool,
}

pub fn effect_label(effect: DesktopEffect) -> &'static str {
    match effect {
        DesktopEffect::Painted => "runs in place, painted on both surfaces",
        DesktopEffect::Palette => "opens a panel/palette on both surfaces",
        DesktopEffect::Feedback => "toast/status feedback on both surfaces",
        DesktopEffect::Partial(_) => "runs; desktop painting is a labelled partial",
    }
}

/// Compose an honest, readable description from registry facts: the
/// action named by the title, its category/domain, how its effect
/// surfaces, its binding and how often Michael has run it.
pub fn describe(entry: &CommandEntry, usage: u32) -> String {
    let action = entry
        .title
        .split_once(": ")
        .map(|(_, rest)| rest)
        .unwrap_or(entry.title)
        .trim_end_matches("...")
        .trim_end_matches('…');
    let domain = domain_of(entry.category, entry.id);
    let mut parts = vec![format!(
        "{action} — {} command in the {} area; {}.",
        entry.category,
        domain.label(),
        effect_label(desktop_effect(entry.cmd))
    )];
    if entry.keys.is_empty() {
        parts.push("No default keybinding; run it from the palette or bind it in Keyboard Shortcuts.".into());
    } else {
        parts.push(format!("Default keybinding: {}.", entry.keys));
    }
    if usage > 0 {
        parts.push(format!(
            "You have run this {usage} time{} (frecency-ranked).",
            if usage == 1 { "" } else { "s" }
        ));
    }
    if entry.contextual {
        parts.push("Contextual command: also surfaced from toolbars/panels.".into());
    }
    parts.join(" ")
}

pub fn meta_for(entry: &CommandEntry, usage: u32) -> RowMeta {
    RowMeta {
        title: entry.title.to_string(),
        description: describe(entry, usage),
        category: entry.category.to_string(),
        domain: domain_of(entry.category, entry.id),
        slug: entry.id.to_string(),
        keys: entry.keys.to_string(),
        usage,
        kind: RowKind::Builtin,
        effect: effect_label(desktop_effect(entry.cmd)),
        risk: String::new(),
        contextual: entry.contextual,
    }
}

/// Composable palette filters. All active filters AND together and
/// compose with the fuzzy query.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PaletteFilters {
    pub domain: Option<Domain>,
    pub category: Option<String>,
    /// Only commands run at least once (frecency history).
    pub recent_only: bool,
    /// Only commands with a default keybinding.
    pub bound_only: bool,
    /// Some(true) = invented AI rows only; Some(false) = hide them.
    pub invented: Option<bool>,
    /// Only rows whose desktop effect label starts with this word
    /// ("opens" / "runs" / "toast").
    pub effect: Option<&'static str>,
}

impl PaletteFilters {
    pub fn active_count(&self) -> usize {
        usize::from(self.domain.is_some())
            + usize::from(self.category.is_some())
            + usize::from(self.recent_only)
            + usize::from(self.bound_only)
            + usize::from(self.invented.is_some())
            + usize::from(self.effect.is_some())
    }

    pub fn is_empty(&self) -> bool {
        self.active_count() == 0
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn matches(&self, meta: &RowMeta) -> bool {
        if let Some(d) = self.domain
            && meta.domain != d
        {
            return false;
        }
        if let Some(c) = &self.category
            && &meta.category != c
        {
            return false;
        }
        if self.recent_only && meta.usage == 0 {
            return false;
        }
        if self.bound_only && meta.keys.is_empty() {
            return false;
        }
        if let Some(want) = self.invented
            && (meta.kind == RowKind::Invented) != want
        {
            return false;
        }
        if let Some(e) = self.effect
            && !meta.effect.starts_with(e)
        {
            return false;
        }
        true
    }

    /// One-line summary of active filters, e.g.
    /// "domain AI · bound only · ✦ invented only".
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(d) = self.domain {
            parts.push(format!("domain {}", d.label()));
        }
        if let Some(c) = &self.category {
            parts.push(format!("category {c}"));
        }
        if self.recent_only {
            parts.push("recently used".into());
        }
        if self.bound_only {
            parts.push("has keybinding".into());
        }
        match self.invented {
            Some(true) => parts.push("✦ invented only".into()),
            Some(false) => parts.push("built-in only".into()),
            None => {}
        }
        if let Some(e) = self.effect {
            parts.push(format!("effect: {e}…"));
        }
        parts.join(" · ")
    }

    /// Tab: cycle domain All → each domain → All.
    pub fn cycle_domain(&mut self) {
        self.domain = match self.domain {
            None => Some(Domain::ALL[0]),
            Some(d) => d.next(),
        };
    }

    /// Ctrl+E: cycle effect class.
    pub fn cycle_effect(&mut self) {
        self.effect = match self.effect {
            None => Some("opens"),
            Some("opens") => Some("runs"),
            Some("runs") => Some("toast"),
            _ => None,
        };
    }

    /// Ctrl+I: invented cycle all → invented only → built-in only → all.
    pub fn cycle_invented(&mut self) {
        self.invented = match self.invented {
            None => Some(true),
            Some(true) => Some(false),
            Some(false) => None,
        };
    }
}

/// One filter chip as rendered: label with live count, active state,
/// and the key that toggles/cycles it.
#[derive(Clone, Debug)]
pub struct FilterChip {
    pub label: String,
    pub count: usize,
    pub active: bool,
    pub key: &'static str,
    /// Which filter this chip controls (desktop click target).
    pub action: ChipAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipAction {
    Domain(Domain),
    Recent,
    Bound,
    Invented,
    Effect,
    Clear,
}

/// Chips for the current row set: one per domain present (with the
/// count that domain would keep), plus the toggle filters. Counts are
/// computed against all rows so Michael sees what focusing yields.
pub fn chips(rows: &[RowMeta], filters: &PaletteFilters) -> Vec<FilterChip> {
    let mut out: Vec<FilterChip> = Vec::new();
    for domain in Domain::ALL {
        let count = rows.iter().filter(|r| r.domain == domain).count();
        if count > 0 {
            out.push(FilterChip {
                label: domain.label().to_string(),
                count,
                active: filters.domain == Some(domain),
                key: "Tab",
                action: ChipAction::Domain(domain),
            });
        }
    }
    out.push(FilterChip {
        label: "Recent".into(),
        count: rows.iter().filter(|r| r.usage > 0).count(),
        active: filters.recent_only,
        key: "Ctrl+R",
        action: ChipAction::Recent,
    });
    out.push(FilterChip {
        label: "Bound".into(),
        count: rows.iter().filter(|r| !r.keys.is_empty()).count(),
        active: filters.bound_only,
        key: "Ctrl+B",
        action: ChipAction::Bound,
    });
    out.push(FilterChip {
        label: "✦ Invented".into(),
        count: rows.iter().filter(|r| r.kind == RowKind::Invented).count(),
        active: filters.invented == Some(true),
        key: "Ctrl+I",
        action: ChipAction::Invented,
    });
    out.push(FilterChip {
        label: match filters.effect {
            Some("opens") => "Opens panel".into(),
            Some("runs") => "Runs in place".into(),
            Some("toast") => "Feedback".into(),
            _ => "Effect".into(),
        },
        count: rows.len(),
        active: filters.effect.is_some(),
        key: "Ctrl+E",
        action: ChipAction::Effect,
    });
    if !filters.is_empty() {
        out.push(FilterChip {
            label: "✕ Clear filters".into(),
            count: filters.active_count(),
            active: true,
            key: "Ctrl+0",
            action: ChipAction::Clear,
        });
    }
    out
}

/// Apply a chip click (desktop) to the filter state.
pub fn apply_chip(filters: &mut PaletteFilters, action: ChipAction) {
    match action {
        ChipAction::Domain(d) => {
            filters.domain = if filters.domain == Some(d) {
                None
            } else {
                Some(d)
            };
        }
        ChipAction::Recent => filters.recent_only = !filters.recent_only,
        ChipAction::Bound => filters.bound_only = !filters.bound_only,
        ChipAction::Invented => filters.cycle_invented(),
        ChipAction::Effect => filters.cycle_effect(),
        ChipAction::Clear => filters.clear(),
    }
}

/// Detail record for the selected row: full metadata plus related
/// commands (same category, most-used first) for the detail pane.
#[derive(Clone, Debug, Default)]
pub struct RowDetail {
    pub title: String,
    pub description: String,
    pub lines: Vec<(String, String)>,
    pub related: Vec<String>,
}

pub fn detail(meta: &RowMeta, rows: &[RowMeta]) -> RowDetail {
    let mut lines: Vec<(String, String)> = vec![
        ("Category".into(), meta.category.clone()),
        ("Domain".into(), meta.domain.label().into()),
        ("Kind".into(), meta.kind.label().into()),
    ];
    if !meta.slug.is_empty() {
        lines.push(("Command id".into(), meta.slug.clone()));
    }
    lines.push((
        "Keybinding".into(),
        if meta.keys.is_empty() {
            "none by default".into()
        } else {
            meta.keys.clone()
        },
    ));
    lines.push(("Effect".into(), meta.effect.into()));
    lines.push(("Surfaces".into(), "TUI + desktop".into()));
    if meta.usage > 0 {
        lines.push(("Times run".into(), meta.usage.to_string()));
    }
    if !meta.risk.is_empty() {
        lines.push(("Risk / authority".into(), meta.risk.clone()));
    }
    if meta.contextual {
        lines.push(("Contextual".into(), "also on toolbars/panels".into()));
    }
    let mut related: Vec<&RowMeta> = rows
        .iter()
        .filter(|r| r.category == meta.category && r.slug != meta.slug)
        .collect();
    related.sort_by_key(|r| std::cmp::Reverse(r.usage));
    RowDetail {
        title: meta.title.clone(),
        description: meta.description.clone(),
        lines,
        related: related
            .into_iter()
            .take(6)
            .map(|r| {
                if r.keys.is_empty() {
                    r.title.clone()
                } else {
                    format!("{}  ({})", r.title, r.keys)
                }
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Command;

    fn meta(domain: Domain, usage: u32, keys: &str, kind: RowKind) -> RowMeta {
        RowMeta {
            title: "AI: Example".into(),
            description: "desc".into(),
            category: "AI".into(),
            domain,
            slug: "ai-example".into(),
            keys: keys.into(),
            usage,
            kind,
            effect: "opens a panel/palette on both surfaces",
            risk: String::new(),
            contextual: false,
        }
    }

    #[test]
    fn domains_classify_by_slug_then_category() {
        assert_eq!(domain_of("AI", "mcp-hub-panel"), Domain::Mcp);
        assert_eq!(domain_of("Agents", "a2a-task-stream"), Domain::Agents);
        assert_eq!(domain_of("AI", "ai-patch-proof"), Domain::Ai);
        assert_eq!(domain_of("Source Control", "scm-status"), Domain::SourceControl);
        assert_eq!(domain_of("Edit", "undo"), Domain::Editor);
    }

    #[test]
    fn filters_compose_and_clear() {
        let rows = vec![
            meta(Domain::Ai, 3, "Ctrl+K", RowKind::Builtin),
            meta(Domain::Ai, 0, "", RowKind::Invented),
            meta(Domain::Editor, 1, "Ctrl+Z", RowKind::Builtin),
        ];
        let mut f = PaletteFilters::default();
        f.domain = Some(Domain::Ai);
        f.recent_only = true;
        assert_eq!(rows.iter().filter(|r| f.matches(r)).count(), 1);
        f.cycle_invented();
        assert_eq!(rows.iter().filter(|r| f.matches(r)).count(), 0);
        f.clear();
        assert!(f.is_empty());
        assert_eq!(rows.iter().filter(|r| f.matches(r)).count(), 3);
    }

    #[test]
    fn description_is_composed_from_registry_facts() {
        let entry = crate::core::registry::entry(Command::SaveAll).unwrap();
        let d = describe(&entry, 2);
        assert!(d.contains("File"), "{d}");
        assert!(d.contains("2 times"), "{d}");
        let m = meta_for(&entry, 0);
        assert_eq!(m.domain, Domain::FilesSearch);
        assert!(!m.slug.is_empty());
    }

    #[test]
    fn chips_carry_live_counts() {
        let rows = vec![
            meta(Domain::Ai, 1, "Ctrl+K", RowKind::Builtin),
            meta(Domain::Mcp, 0, "", RowKind::Invented),
        ];
        let chips = chips(&rows, &PaletteFilters::default());
        assert!(chips.iter().any(|c| c.label == "AI" && c.count == 1));
        assert!(chips.iter().any(|c| c.label == "MCP" && c.count == 1));
        assert!(chips.iter().any(|c| c.label == "Recent" && c.count == 1));
    }
}
