#!/usr/bin/env python3
"""Offline viability eval for term-ed multi-line completions.

Replays held-out code from this repo: hide N lines at a block
boundary, predict with each source, score exact match, normalised
line overlap, identifier grounding and latency — per preset.

Sources:
  structure / pattern / next-edit mirrors of the deterministic core
  (src/core/multiline_completion.rs), always available.
  model: any OpenAI-compatible endpoint (local ONNX server or
  provider) via --endpoint/--model, using the same Qwen2.5-Coder
  FIM prompt the editor sends. Without an endpoint the model rows
  report "unavailable" honestly instead of fabricating numbers.

Usage:
  python3 tools/completion-eval.py                 # deterministic
  python3 tools/completion-eval.py --endpoint http://127.0.0.1:11434/v1 \
      --model onnx-community/Qwen2.5-Coder-0.5B-Instruct
  python3 tools/completion-eval.py --json out.json --samples 60

Defaults in MultilineCompletionConfig presets are justified by this
eval; re-run after changing confidence floor / context / temperature.
No cargo involved (Michael's no-cargo-test cadence).
"""
import argparse, json, os, random, re, statistics, sys, time
import urllib.request

PRESETS = {
    "conservative": dict(max_lines=4, min_confidence=60, temperature=0.1, max_tokens=160),
    "balanced": dict(max_lines=12, min_confidence=35, temperature=0.2, max_tokens=384),
    "aggressive": dict(max_lines=30, min_confidence=20, temperature=0.35, max_tokens=768),
    "local-only": dict(max_lines=12, min_confidence=35, temperature=0.2, max_tokens=384),
    "ai-max": dict(max_lines=40, min_confidence=15, temperature=0.3, max_tokens=1024),
}
KEYWORDS = set("""fn let mut if else match for while loop return struct enum impl trait pub use mod const static self Self true false None Some Ok Err class public private void int string bool var new async await function export import from def True False in is not and or with as pass raise try except finally this namespace using""".split())
EXT_LANG = {".rs": "rust", ".cs": "csharp", ".ts": "typescript", ".js": "javascript", ".py": "python"}


def identifiers(text):
    return [i for i in re.findall(r"[A-Za-z_][A-Za-z0-9_]*", text) if len(i) > 1]


def grounding(pred, known):
    ids = [i for i in identifiers(pred) if i not in KEYWORDS]
    if not ids:
        return 1.0
    return sum(1 for i in ids if i in known) / len(ids)


def score(pred, held, known):
    norm = lambda s: [l.strip() for l in s.splitlines() if l.strip()]
    p, h = norm(pred), norm(held)
    exact = p == h
    overlap = (sum(1 for l in h if l in p) / len(h)) if h else 0.0
    return exact, overlap, grounding(pred, known)


def shape(line):
    return re.sub(r"[A-Za-z0-9_]+", "#", line)


def predict_structure(prefix, lang):
    lines = [l for l in prefix.splitlines() if l.strip()]
    if not lines:
        return ""
    prev = lines[-1].strip()
    indent = re.match(r"[ \t]*", prefix.splitlines()[-2] if len(prefix.splitlines()) > 1 else "").group(0)
    if lang == "python":
        return indent + "    pass" if prev.endswith(":") else ""
    opens = prefix.count("{") - prefix.count("}")
    if prev.endswith("{") and "match " in prev:
        return f"{indent}    _ => {{}}\n{indent}}}"
    if opens > 0:
        return "\n".join("    " * d + "}" for d in range(min(opens, 3) - 1, -1, -1))
    return ""


def predict_pattern(prefix):
    lines = [l for l in prefix.splitlines() if l.strip()]
    if len(lines) < 2:
        return ""
    recent = lines[-4:]
    s0 = shape(recent[-1])
    if sum(1 for l in recent if shape(l) == s0) < 2:
        return ""
    return re.sub(r"\d+", lambda m: str(int(m.group(0)) + 1), recent[-1])


def fim_prompt(prefix, suffix):
    return f"<|fim_prefix|>{prefix[-2400:]}<|fim_suffix|>{suffix[:800]}<|fim_middle|>"


def predict_model(endpoint, model, prefix, suffix, preset, api_key):
    body = json.dumps({
        "model": model,
        "messages": [{"role": "user", "content": fim_prompt(prefix, suffix)}],
        "temperature": preset["temperature"], "top_p": 0.95,
        "max_tokens": preset["max_tokens"], "stream": False,
    }).encode()
    req = urllib.request.Request(endpoint.rstrip("/") + "/chat/completions", data=body,
                                 headers={"Content-Type": "application/json"})
    if api_key:
        req.add_header("Authorization", f"Bearer {api_key}")
    with urllib.request.urlopen(req, timeout=30) as resp:
        data = json.load(resp)
    text = data["choices"][0]["message"]["content"]
    text = re.sub(r"<\|fim_\w+\|>|<\|endoftext\|>", "", text)
    if "```" in text:
        text = text.split("```")[1].split("\n", 1)[-1]
    return "\n".join(text.strip("\n").splitlines()[: preset["max_lines"]])


def collect_samples(root, n, hide, seed):
    rng = random.Random(seed)
    files = []
    for dirpath, dirs, names in os.walk(os.path.join(root, "src")):
        dirs[:] = [d for d in dirs if d not in ("target",)]
        for name in names:
            if os.path.splitext(name)[1] in EXT_LANG:
                files.append(os.path.join(dirpath, name))
    rng.shuffle(files)
    samples = []
    for path in files:
        try:
            lines = open(path, encoding="utf-8", errors="ignore").read().splitlines()
        except OSError:
            continue
        starts = [i for i, l in enumerate(lines[:-hide])
                  if l.rstrip().endswith("{") or l.rstrip().endswith(":") or l.rstrip().endswith("=>")]
        if not starts:
            continue
        at = rng.choice(starts) + 1
        held = "\n".join(lines[at:at + hide])
        if not held.strip():
            continue
        samples.append(dict(
            path=os.path.relpath(path, root), lang=EXT_LANG[os.path.splitext(path)[1]],
            prefix="\n".join(lines[:at]) + "\n", suffix="\n".join(lines[at + hide:at + hide + 30]),
            held=held))
        if len(samples) >= n:
            break
    return samples


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--root", default=os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    ap.add_argument("--samples", type=int, default=40)
    ap.add_argument("--hide", type=int, default=6)
    ap.add_argument("--seed", type=int, default=7)
    ap.add_argument("--endpoint", default=os.environ.get("TERMED_COMPLETION_ENDPOINT", ""))
    ap.add_argument("--model", default=os.environ.get("TERMED_COMPLETION_MODEL", ""))
    ap.add_argument("--api-key-env", default="")
    ap.add_argument("--json", default="")
    args = ap.parse_args()

    samples = collect_samples(args.root, args.samples, args.hide, args.seed)
    if not samples:
        print("no samples found under src/", file=sys.stderr)
        return 1
    api_key = os.environ.get(args.api_key_env, "") if args.api_key_env else ""
    results = {}
    for preset_name, preset in PRESETS.items():
        for source in ("structure", "pattern", "model"):
            rows = []
            for s in samples:
                known = set(identifiers(s["prefix"] + " " + s["suffix"]))
                t0 = time.perf_counter()
                try:
                    if source == "structure":
                        pred = predict_structure(s["prefix"], s["lang"])
                    elif source == "pattern":
                        pred = predict_pattern(s["prefix"])
                    elif args.endpoint and args.model:
                        pred = predict_model(args.endpoint, args.model, s["prefix"], s["suffix"], preset, api_key)
                    else:
                        pred = None
                except Exception as e:  # model down/slow: honest row
                    pred = None
                    rows.append(dict(error=str(e)[:120]))
                    continue
                ms = (time.perf_counter() - t0) * 1000
                if pred is None:
                    rows.append(dict(unavailable=True))
                    continue
                pred = "\n".join(pred.splitlines()[: preset["max_lines"]])
                exact, overlap, ground = score(pred, s["held"], known)
                rows.append(dict(shown=bool(pred.strip()), exact=exact, overlap=overlap,
                                 grounding=ground, ms=ms))
            shown = [r for r in rows if r.get("shown")]
            results[f"{preset_name}/{source}"] = dict(
                samples=len(rows), shown=len(shown),
                shown_rate=len(shown) / len(rows) if rows else 0,
                exact_rate=(sum(r["exact"] for r in shown) / len(shown)) if shown else 0,
                mean_overlap=(statistics.mean(r["overlap"] for r in shown)) if shown else 0,
                mean_grounding=(statistics.mean(r["grounding"] for r in shown)) if shown else 0,
                median_ms=(statistics.median(r["ms"] for r in shown)) if shown else 0,
                unavailable=sum(1 for r in rows if r.get("unavailable")),
                errors=sum(1 for r in rows if r.get("error")),
            )
    print(f"{'preset/source':28} {'shown':>6} {'exact':>6} {'overlap':>8} {'ground':>7} {'med ms':>8}")
    for name, r in results.items():
        note = " (unavailable: no endpoint)" if r["unavailable"] == r["samples"] else ""
        print(f"{name:28} {r['shown_rate']:6.0%} {r['exact_rate']:6.0%} "
              f"{r['mean_overlap']:8.2f} {r['mean_grounding']:7.0%} {r['median_ms']:8.1f}{note}")
    print(f"\nsamples={len(samples)} hide={args.hide} seed={args.seed} "
          f"langs={sorted(set(s['lang'] for s in samples))}")
    if args.json:
        json.dump(results, open(args.json, "w"), indent=2)
        print(f"wrote {args.json}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
