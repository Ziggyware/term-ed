#!/usr/bin/env python3
"""Scaffold a live-input feature module + wiring checklist in seconds.

Usage:
  scripts/feature_scaffold.py ai_live_security --ue UE-421,UE-422 \
      --title "AI: Security Posture" --slug ai.security-posture

Emits src/core/<name>.rs built on ai_live_harness (paths, JSONL,
atomic rotation, panel lines already wired), registers it in
src/core/mod.rs, and prints the exact remaining wiring rows
(command_table row, desktop_effect arm, dispatch) with file/line
anchors — paste, don't hunt. Refuses to overwrite an existing file.
The panel body is a TODO with honest empty state; replacing it with
real inputs is the feature work, everything else is done.
"""
import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

TEMPLATE = '''//! Live-input adapters: {title} ({ues}).
//! Built on ai_live_harness — gather real inputs, format rows.
//! Honesty: absent store = named empty state, never fake rows.

use std::path::{{Path, PathBuf}};

use super::ai_live_harness as harness;

pub fn store_path(root: &Path) -> PathBuf {{
    harness::store_path(root, "{store}.jsonl")
}}

/// Panel lines for {title}. TODO(feature): feed from real state
/// (hub/roster/settings/git/buffers) — the store read below is the
/// persisted half; delete this comment when both halves are live.
pub fn panel_lines(root: &Path) -> Vec<String> {{
    let path = store_path(root);
    let read = harness::read_jsonl(&path);
    let mut lines = vec![harness::panel_header(
        "{title}",
        &[("entries", read.values.len()), ("malformed", read.malformed)],
    )];
    if !read.present {{
        lines.extend(harness::empty_state(
            "entries",
            &path,
            "the writer this feature adds (name it here)",
        ));
        return lines;
    }}
    if let Some(w) = harness::malformed_line(&read, &path) {{
        lines.push(w);
    }}
    for value in &read.values {{
        lines.push(format!("{{value}}"));
    }}
    lines
}}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn absent_store_is_honest_empty_state() {{
        let lines = panel_lines(Path::new("/nonexistent-termed-root"));
        assert!(lines.iter().any(|l| l.contains("No entries yet")));
    }}
}}
'''


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("module", help="e.g. ai_live_security")
    ap.add_argument("--ue", required=True, help="UE-421,UE-422")
    ap.add_argument("--title", required=True, help='"AI: Security Posture"')
    ap.add_argument("--slug", required=True, help="ai.security-posture")
    args = ap.parse_args()

    path = ROOT / "src/core" / f"{args.module}.rs"
    if path.exists():
        sys.exit(f"{path} exists — refusing to overwrite")
    store = args.module.replace("ai_live_", "").replace("_", "-")
    path.write_text(TEMPLATE.format(
        title=args.title, ues=args.ue.replace(",", "/"), store=store))

    mod = ROOT / "src/core/mod.rs"
    text = mod.read_text()
    if f"pub mod {args.module};" not in text:
        anchor = "pub mod ai_live_harness;"
        text = text.replace(anchor, anchor + f"\npub mod {args.module};", 1)
        mod.write_text(text)

    variant = "".join(w.capitalize() for w in re.split(r"[^a-z0-9]+", args.slug) if w)
    print(f"created {path.relative_to(ROOT)} + mod.rs registration")
    print("\nRemaining wiring (paste these):")
    print(f'1. src/commands.rs command_table! row:\n'
          f'   {variant}, "{args.slug}", "{args.title}", "";')
    print(f"2. src/core/registry.rs desktop_effect exhaustive match arm:\n"
          f"   {variant} => DesktopEffect::Full,  // or Partial(\"reason\") honestly")
    print(f"3. dispatch (grep an existing panel command for the pattern):\n"
          f"   rg -n 'panel_lines' src/app/ | head")
    print(f"4. ledger when done:\n"
          f"   scripts/ledger.py complete {args.ue.replace(',', ' ')} "
          f"--round N --note \"live-wired via {args.module}\"")
    return 0


if __name__ == "__main__":
    sys.exit(main())
