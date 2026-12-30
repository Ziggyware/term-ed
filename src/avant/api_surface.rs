//! AV-61 — API Surface Cartographer.
//!
//! Libraries live or die by their public surface, but a plain diff cannot
//! say whether a change breaks consumers. This core extracts public
//! declarations (Rust `pub …`, TypeScript/JavaScript `export …`, Python
//! top-level `def`/`class`) into normalised signatures and diffs two
//! surfaces key by key (kind + name). Added declarations are compatible;
//! removed or signature-changed declarations are breaking. It is a map of
//! the surface itself — distinct from AV-57 (release notes from commits)
//! and from skeleton folding, which preserves entry points for reading
//! rather than judging compatibility.
//!
//! This is **not** verification gates (in flight): it classifies the
//! shape of a change; it runs nothing.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DeclKind {
    Function,
    Struct,
    Class,
    Enum,
    Trait,
    Interface,
    TypeAlias,
    Const,
    Static,
}

impl DeclKind {
    fn as_str(self) -> &'static str {
        match self {
            DeclKind::Function => "function",
            DeclKind::Struct => "struct",
            DeclKind::Class => "class",
            DeclKind::Enum => "enum",
            DeclKind::Trait => "trait",
            DeclKind::Interface => "interface",
            DeclKind::TypeAlias => "type",
            DeclKind::Const => "const",
            DeclKind::Static => "static",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub kind: DeclKind,
    pub name: String,
    pub signature: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApiDiff {
    pub added: Vec<Declaration>,
    pub removed: Vec<Declaration>,
    pub changed: Vec<ChangedDeclaration>,
    pub breaking: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedDeclaration {
    pub kind: DeclKind,
    pub name: String,
    pub before: Vec<String>,
    pub after: Vec<String>,
}

fn kind_for(keyword: &str) -> Option<DeclKind> {
    Some(match keyword {
        "fn" | "function" | "def" => DeclKind::Function,
        "struct" => DeclKind::Struct,
        "class" => DeclKind::Class,
        "enum" => DeclKind::Enum,
        "trait" => DeclKind::Trait,
        "interface" => DeclKind::Interface,
        "type" => DeclKind::TypeAlias,
        "const" => DeclKind::Const,
        "static" => DeclKind::Static,
        _ => return None,
    })
}

fn clean_name(token: &str) -> String {
    // Name ends at the first non-identifier char: `render(w:` -> `render`,
    // `Widget<T>` -> `Widget`. Trimming only the ends left `render(w`.
    let token = token.trim_start_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
    token
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect()
}

/// Extract public declarations from source text, line by line. A line is
/// public when it starts with `pub`, `export`, or `public`, or is a
/// top-level Python/TS `def`/`class`/`interface`/`type` whose name does
/// not start with `_`. Signatures are whitespace-normalised with trailing
/// `{`, `:`, or `;` stripped, so reformatting alone never reads as change.
pub fn extract(source: &str) -> Vec<Declaration> {
    let mut out = Vec::new();
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('#') {
            continue;
        }
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        if tokens.is_empty() {
            continue;
        }
        let first = tokens[0].trim_end_matches('(');
        let public_line = matches!(first, "pub" | "pub(" | "export" | "public")
            || matches!(first, "def" | "class" | "interface" | "type");
        if !public_line {
            continue;
        }
        // Find the declaration keyword, skipping visibility/async/default
        // modifiers and Rust's `pub(crate)` spelling.
        let mut keyword_at = None;
        for (index, token) in tokens.iter().enumerate() {
            let token = token.trim_matches(|c: char| c == '(' || c == ')');
            if kind_for(token).is_some() {
                keyword_at = Some(index);
                break;
            }
            if index > 3 {
                break;
            }
        }
        let Some(keyword_at) = keyword_at else {
            continue;
        };
        let kind = kind_for(tokens[keyword_at].trim_matches(|c: char| c == '(' || c == ')'))
            .expect("keyword checked above");
        let Some(name_token) = tokens.get(keyword_at + 1) else {
            continue;
        };
        let name = clean_name(name_token);
        if name.is_empty() || name.starts_with('_') {
            continue;
        }
        let signature = trimmed
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .trim_end_matches(['{', ':', ';'])
            .trim()
            .to_string();
        out.push(Declaration {
            kind,
            name,
            signature,
        });
    }
    out.sort_by(|a, b| {
        a.kind
            .as_str()
            .cmp(b.kind.as_str())
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.signature.cmp(&b.signature))
    });
    out.dedup();
    out
}

type SurfaceKey = (DeclKind, String);

fn by_key(surface: &[Declaration]) -> BTreeMap<SurfaceKey, Vec<Declaration>> {
    let mut map: BTreeMap<SurfaceKey, Vec<Declaration>> = BTreeMap::new();
    for declaration in surface {
        map.entry((declaration.kind, declaration.name.clone()))
            .or_default()
            .push(declaration.clone());
    }
    map
}

/// Diff two public surfaces. Same kind+name with a different normalised
/// signature set is a change (breaking); a kind change reads as a removal
/// plus an addition, and is therefore breaking too.
pub fn diff(before: &[Declaration], after: &[Declaration]) -> ApiDiff {
    let before_map = by_key(before);
    let after_map = by_key(after);
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut changed = Vec::new();
    for (key, decls) in &after_map {
        match before_map.get(key) {
            None => added.extend(decls.iter().cloned()),
            Some(old) => {
                let old_sigs: Vec<&str> = old.iter().map(|d| d.signature.as_str()).collect();
                let new_sigs: Vec<&str> = decls.iter().map(|d| d.signature.as_str()).collect();
                if old_sigs != new_sigs {
                    changed.push(ChangedDeclaration {
                        kind: key.0,
                        name: key.1.clone(),
                        before: old_sigs.iter().map(|s| s.to_string()).collect(),
                        after: new_sigs.iter().map(|s| s.to_string()).collect(),
                    });
                }
            }
        }
    }
    for (key, decls) in &before_map {
        if !after_map.contains_key(key) {
            removed.extend(decls.iter().cloned());
        }
    }
    let breaking = !removed.is_empty() || !changed.is_empty();
    ApiDiff {
        added,
        removed,
        changed,
        breaking,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_public_declarations_across_languages() {
        let source = "\
pub fn render(node: &Node) -> String;
pub struct Node { id: u64 }
fn private_helper() {}
export function draw(ctx: Ctx): void {
export class Widget {}
def build_site(root):
class _Hidden {}
";
        let decls = extract(source);
        let names: Vec<&str> = decls.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["Widget", "build_site", "draw", "render", "Node"]
        );
        assert!(decls.iter().all(|d| !d.signature.ends_with('{')));
    }

    #[test]
    fn additions_are_compatible_and_removals_break() {
        let before = extract("pub fn a(x: u32);\npub fn b();");
        let after = extract("pub fn a(x: u32);\npub fn c(y: u32);");
        let diff = diff(&before, &after);
        assert!(diff.breaking);
        assert_eq!(
            diff.added
                .iter()
                .map(|d| d.name.as_str())
                .collect::<Vec<_>>(),
            vec!["c"]
        );
        assert_eq!(
            diff.removed
                .iter()
                .map(|d| d.name.as_str())
                .collect::<Vec<_>>(),
            vec!["b"]
        );
        assert!(diff.changed.is_empty());
    }

    #[test]
    fn signature_changes_break_but_reformatting_does_not() {
        let before = extract("pub fn render(node: &Node) -> String;");
        let same = extract("pub   fn   render(node: &Node)   ->   String;");
        assert!(!diff(&before, &same).breaking);
        let changed = extract("pub fn render(node: &Node, depth: u32) -> String;");
        let diff = diff(&before, &changed);
        assert!(diff.breaking);
        assert_eq!(diff.changed.len(), 1);
        assert_eq!(diff.changed[0].name, "render");
    }

    #[test]
    fn purely_additive_growth_is_not_breaking() {
        let before = extract("pub fn a();");
        let after = extract("pub fn a();\npub struct New { x: u32 }");
        let diff = diff(&before, &after);
        assert!(!diff.breaking);
        assert_eq!(diff.added.len(), 1);
    }
}
