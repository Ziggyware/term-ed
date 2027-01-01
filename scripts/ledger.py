#!/usr/bin/env python3
"""Ledger bookkeeping for feature rounds — no more hand-editing counts.

Usage:
  scripts/ledger.py counts                 # entries per file vs index claims
  scripts/ledger.py validate               # exit 1 if counts/UE dupes drift
  scripts/ledger.py complete UE-421 UE-422 --round 36 --note "live-wired via ai_live_x"
  scripts/ledger.py warnings build.log     # warning count from a build log

`complete` moves each UE entry from features-incomplete.md to
features-completed.md (entry text preserved, State/Remaining lines
kept as history), rewrites the three counts in features-index.md,
appends the round update paragraph, and validates. Entries are
`- **UE-NNN ...**` blocks with indented continuation lines.
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DOCS = ROOT / "docs"
FILES = {
    "completed": DOCS / "features-completed.md",
    "incomplete": DOCS / "features-incomplete.md",
    "not-started": DOCS / "features-not-started.md",
}
INDEX = DOCS / "features-index.md"
ENTRY = re.compile(r"^- (?:\*\*(.+?)\*\*|(.*)$)", re.M)


def entries(text):
    """(title, block) per top-level `- **...**` entry."""
    starts = [m.start() for m in ENTRY.finditer(text)]
    out = []
    for i, s in enumerate(starts):
        e = starts[i + 1] if i + 1 < len(starts) else len(text)
        block = text[s:e].rstrip() + "\n"
        m = ENTRY.match(block)
        out.append((m.group(1) or m.group(2), block))
    return out


def counts():
    return {k: len(entries(p.read_text())) for k, p in FILES.items()}


def ue_ids(text):
    return [m.group(1) for t, _ in entries(text)
            if (m := re.match(r"UE-(\d+)\b", t))]


def validate():
    problems = []
    c = counts()
    index = INDEX.read_text()
    for name, n in c.items():
        m = re.search(rf"features-{name}\.md\]\(features-{name}\.md\) — \*\*(\d+)\*\*", index)
        if not m:
            problems.append(f"index: no count line for {name}")
        elif int(m.group(1)) != n:
            problems.append(f"index says {name}={m.group(1)}, file has {n}")
    seen = {}
    for name, p in FILES.items():
        if name == "not-started":
            continue
        for ue in ue_ids(p.read_text()):
            if ue in seen:
                problems.append(f"UE-{ue} in both {seen[ue]} and {name}")
            seen[ue] = name
    return problems


def complete(ues, round_no, note):
    inc_path, comp_path = FILES["incomplete"], FILES["completed"]
    inc, comp = inc_path.read_text(), comp_path.read_text()
    moved = []
    for ue in ues:
        hit = [b for t, b in entries(inc) if t.startswith(ue + " ") or t == ue]
        if len(hit) != 1:
            sys.exit(f"{ue}: {len(hit)} incomplete entries match — fix by hand")
        inc = inc.replace(hit[0], "", 1)
        moved.append(hit[0])
    inc_path.write_text(re.sub(r"\n{3,}", "\n\n", inc))
    comp_path.write_text(comp.rstrip() + "\n" + "".join(moved))
    c = counts()
    index = INDEX.read_text()
    for name, n in c.items():
        index = re.sub(
            rf"(features-{name}\.md\]\(features-{name}\.md\) — \*\*)\d+(\*\*)",
            rf"\g<1>{n}\g<2>", index)
    ids = "/".join(u.replace("UE-", "") for u in ues)
    index = index.rstrip() + (
        f"\n\nUpdate (round {round_no} finish-incomplete): UE-{ids} {note}, "
        f"moved incomplete -> completed via scripts/ledger.py. Counts now "
        f"completed {c['completed']} / incomplete {c['incomplete']} / "
        f"not-started {c['not-started']}.\n")
    INDEX.write_text(index)
    print(f"moved {len(moved)}; counts {c}")


def main(argv):
    if not argv or argv[0] == "counts":
        print(counts())
    elif argv[0] == "validate":
        problems = validate()
        print("\n".join(problems) if problems else "ledger OK", counts())
        return 1 if problems else 0
    elif argv[0] == "complete":
        ues = [a for a in argv[1:] if a.startswith("UE-")]
        round_no = argv[argv.index("--round") + 1] if "--round" in argv else "?"
        note = argv[argv.index("--note") + 1] if "--note" in argv else "completed"
        complete(ues, round_no, note)
        return main(["validate"])
    elif argv[0] == "warnings":
        log = Path(argv[1]).read_text(errors="replace")
        n = len(re.findall(r"^warning", log, re.M))
        print(f"warnings: {n} (target 0; record in ledger, ratchet down)")
    else:
        sys.exit(__doc__)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
