#!/usr/bin/env python3
"""Multi-AI maximal-throughput dispatcher for term-ed feature rounds.

Michael's order (2027-01-01): "use other ai systems to make changes so
that maximal thruput is achieved."

Doctrine (his research map): external AI output is UNTRUSTED. Lanes race
in parallel; nothing lands without the deterministic verification gate.
Muse subagents are the reliable backbone (they edit the repo directly
with disjoint file ownership); external lanes multiply throughput by
drafting packets (implementation plans / code) that a Muse builder then
integrates, or that pass the gate as standalone modules.

Lanes (probed 2027-01-01, see docs/multi-ai-throughput.md):
  kono:free:fast / free:auto / free:smart / free:code / free:reasoning
      https://kono-router-1.onrender.com/v1/chat/completions (authenticated via custom.kono-router helper;
      auth does not widen the free pool - exhaustion at concurrency 3-4 probed)
  nokey:free:code|smart|fast|reasoning
      via custom connector helper; BLOCKED from sandbox (authd 403,
      credentials not available to sandbox) until policy allows it.
  muse: packet brief files for parallel Muse subagent builders.
  local: no llama-server/ollama/model on this VM (probed; none).

Usage:
  dispatch.py packetize --count 50 --out packets.json
  dispatch.py run --packets packets.json --lanes kono:free:fast,kono:free:auto \
      --concurrency 8 --hedge-after 45 --out results/
  dispatch.py report --results results/
  dispatch.py probe            # lane health, one small code task each
"""
import argparse, concurrent.futures as cf, json, os, re, subprocess
import sys, time, urllib.request, urllib.error
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
KONO = "https://kono-router-1.onrender.com"
NOKEY_HELPER = Path.home() / "workspace/custom-connectors/custom.nokey-router/bin/router.py"
KONO_HELPER = Path.home() / "workspace/custom-connectors/custom.kono-router/bin/kono.py"  # authenticated via custom.kono-router surrogate; no key here
BANNED = re.compile(r"copy.selection|wrap.selection|extract.*selection|"
                    r"sort.lines.by|toggle.trailing|insert.file.name", re.I)
FAKE = re.compile(r"todo!\(\)|unimplemented!\(\)|placeholder|hardcoded|"
                  r"sample data|Lorem", re.I)

# ---------------------------------------------------------------- packets
def parse_incomplete(limit):
    text = (ROOT / "docs/features-incomplete.md").read_text()
    items, cur = [], None
    for line in text.splitlines():
        m = re.match(r"- \*\*(.+?)\*\*", line)
        if m:
            if cur: items.append(cur)
            cur = {"title": m.group(1), "body": []}
        elif cur and line.startswith("  "):
            cur["body"].append(line.strip())
    if cur: items.append(cur)
    return [{"id": f"PKT-{i+1:03d}", "title": it["title"],
             "spec": " ".join(it["body"]),
             # disjoint ownership: each packet owns one new module file;
             # shared files (registry/dispatch/mod.rs) are integrated by
             # the coordinator only, never by parallel lanes.
             "owned_files": [f"src/core/ai_live_pkt{i+1:03d}.rs"],
             "done": ["live inputs only, no fake-static/zero-state data",
                      "both surfaces via shared core (palette at minimum)",
                      "settings toggle changes real behavior",
                      "honest partials in ledger; no banned trivial items"]}
            for i, it in enumerate(items[:limit])]

def brief(p):
    # KONO lanes are agentic by default and answer "I'll explore the
    # workspace" (probed 2027-01-01: 0/8 gate-pass). Direct-answer
    # framing is required for usable drafts.
    return ("DIRECT ANSWER ONLY. You have no tools and no workspace "
            "access. Do not say you will explore. Output plan and code "
            f"now.\n\nterm-ed (Rust ultra-modern editor) feature packet {p['id']}: "
            f"{p['title']}\nSpec: {p['spec']}\n"
            f"You own ONLY: {', '.join(p['owned_files'])}. Do not touch "
            f"shared registry/dispatch files; the coordinator integrates.\n"
            f"Done when: {'; '.join(p['done'])}.\n"
            "Return: (1) a concise implementation plan naming exact "
            "functions/types, (2) Rust code for the owned module using "
            "only std + existing term-ed patterns (live inputs passed in "
            "as parameters, no invented APIs, no placeholder data), "
            "(3) risks/unknowns. Code in one ```rust block.")

# ---------------------------------------------------------------- lanes
def kono_call(model, prompt, timeout):
    # Authenticated through the custom.kono-router connector helper
    # (surrogate credential exchange; the key never appears here).
    # Probed 2027-01-01 authenticated: auth works from sandbox, but
    # capacity is unchanged - free lanes still exhaust the shared
    # pool (47-79k exhaustion text at concurrency 3-4). Keep
    # concurrency low; specific model ids can succeed via fallback.
    import tempfile
    t = time.time()
    with tempfile.NamedTemporaryFile("w", suffix=".md", delete=False) as f:
        f.write(prompt); pf = f.name
    try:
        r = subprocess.run([sys.executable, str(KONO_HELPER), "chat",
            "--model", model, "--prompt-file", pf,
            "--system", "You are a senior Rust engineer. Be concrete, no filler.",
            "--max-tokens", "4096", "--timeout", str(int(timeout))],
            capture_output=True, text=True, timeout=timeout + 30)
    finally:
        os.unlink(pf)
    try:
        d = json.loads(r.stdout)
    except Exception:
        raise RuntimeError(f"kono helper failed: {(r.stderr or r.stdout)[-300:]}")
    if not d.get("content"):
        raise RuntimeError(f"kono HTTP {d.get('http')}: {str(d.get('error'))[:200]}")
    return {"content": d["content"], "model": d.get("model_returned", model),
            "provider": "kono-auth", "usage": d.get("usage"),
            "secs": d.get("seconds", round(time.time() - t, 2))}

def nokey_call(model, prompt, timeout):
    t = time.time()
    r = subprocess.run([sys.executable, str(NOKEY_HELPER), "chat",
        "--model", model, "--prompt", prompt, "--max-tokens", "4096"],
        capture_output=True, text=True, timeout=timeout)
    if r.returncode != 0:
        raise RuntimeError((r.stderr or r.stdout)[-400:])
    return {"content": r.stdout, "model": model, "provider": "nokey",
            "usage": None, "secs": round(time.time() - t, 2)}

REGISTRY = json.loads((ROOT / "tools/multi-ai/providers.json").read_text())
PROVIDERS = {p["slug"]: p for p in REGISTRY["providers"]}
_COOLDOWN = {}  # lane -> epoch when 429 backoff ends (per-process)

def provider_call(slug, model, prompt, timeout):
    """Direct free-provider lane from providers.json. Keyed lanes go
    through the connector helper (surrogate credential, never a key
    here); no-key lanes call the OpenAI-compatible endpoint directly.
    Direct lanes bypass KONO pool exhaustion = real parallelism."""
    prov = PROVIDERS[slug]
    wait = _COOLDOWN.get(slug, 0) - time.time()
    if wait > 0:
        raise RuntimeError(f"{slug} in 429 cooldown {wait:.0f}s")
    t = time.time()
    if prov["status"].startswith("no-key"):
        payload = json.dumps({"model": model, "max_tokens": 4096,
            "messages": [{"role": "user", "content": prompt}]}).encode()
        req = urllib.request.Request(
            prov["base_url"].rstrip("/") + "/chat/completions",
            data=payload, headers={"Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(req, timeout=timeout) as r:
                d = json.loads(r.read())
        except urllib.error.HTTPError as e:
            if e.code == 429: _COOLDOWN[slug] = time.time() + 60
            raise RuntimeError(f"{slug} HTTP {e.code}: {e.read()[:200]!r}")
        return {"content": d["choices"][0]["message"]["content"],
                "model": d.get("model", model), "provider": slug,
                "usage": d.get("usage"), "secs": round(time.time() - t, 2)}
    helper = Path(os.path.expanduser(prov["helper"]))
    r = subprocess.run([sys.executable, str(helper), "--model", model],
        input=prompt, capture_output=True, text=True, timeout=timeout)
    try:
        d = json.loads(r.stdout)
    except Exception:
        raise RuntimeError(f"{slug} helper failed: {(r.stderr or r.stdout)[-300:]}")
    if d.get("http") == 429:
        _COOLDOWN[slug] = time.time() + 60
    if r.returncode != 0 or not d.get("content"):
        raise RuntimeError(f"{slug} HTTP {d.get('http')}: {str(d.get('error'))[:200]}")
    return {"content": d["content"], "model": d.get("model_returned", model),
            "provider": slug, "usage": d.get("usage"),
            "secs": d.get("seconds", round(time.time() - t, 2))}

def lane_call(lane, prompt, timeout):
    kind, _, model = lane.partition(":")
    if kind == "kono": return kono_call(model, prompt, timeout)
    if kind == "nokey": return nokey_call(model, prompt, timeout)
    if kind in PROVIDERS: return provider_call(kind, model, prompt, timeout)
    raise ValueError(f"lane {lane} is not dispatchable here (muse = briefs)")

def auto_lanes():
    """Round-robin lane list from registry: connected/no-key first.
    Needs-key lanes included only once status flips to connected."""
    lanes = []
    for prov in REGISTRY["providers"]:
        if prov["status"] in ("connected",) or prov["status"].startswith("no-key"):
            lanes.append(f"{prov['slug']}:{prov['models'][0]}")
    return lanes

# ---------------------------------------------------------------- gate
def verify(packet, content):
    """Deterministic gate. External output never lands unverified."""
    checks = {}
    checks["nonempty"] = len(content.strip()) > 200
    checks["not_router_exhaustion"] = "[kono-router] Every provider" not in content
    checks["no_banned_class"] = not BANNED.search(packet["title"])
    checks["no_fake_static"] = not FAKE.search(content)
    code = re.findall(r"```rust\n(.*?)```", content, re.S)
    checks["has_rust_block"] = bool(code)
    checks["rustfmt_parses"] = False
    if code:
        try:
            r = subprocess.run(["rustfmt", "--edition", "2021", "--check"],
                input=code[0], capture_output=True, text=True, timeout=30)
            # rustfmt exits 1 on formatting diffs but errors distinctly
            # on parse failure; treat 'error' in stderr as parse failure.
            checks["rustfmt_parses"] = "error" not in r.stderr.lower()
        except Exception:
            checks["rustfmt_parses"] = False
    checks["mentions_live_inputs"] = bool(re.search(
        r"live|input|buffer|diagnostic|git|settings|roster|trace",
        content, re.I))
    return checks, all(checks.values())

# ---------------------------------------------------------------- run
def run_packet(packet, lanes, hedge_after, timeout, outdir):
    """Race lanes: start lane[0]; if no result in hedge_after secs,
    start lane[1], etc. First gate-passing result wins."""
    prompt, attempts, started = brief(packet), [], time.time()
    with cf.ThreadPoolExecutor(max_workers=len(lanes)) as ex:
        futs, idx = {}, 0
        def launch(i):
            futs[ex.submit(lane_call, lanes[i], prompt, timeout)] = lanes[i]
        launch(0); idx = 1
        pending = set(futs)
        while pending:
            done, pending = cf.wait(pending, timeout=hedge_after,
                                    return_when=cf.FIRST_COMPLETED)
            if not done and idx < len(lanes):
                launch(idx); idx += 1; pending = set(futs) - set()
                pending = {f for f in futs if not f.done()}
                continue
            for f in done:
                lane = futs[f]
                try:
                    res = f.result()
                    checks, ok = verify(packet, res["content"])
                    attempts.append({"lane": lane, "secs": res["secs"],
                        "model": res["model"], "gate": checks, "ok": ok})
                    if not ok:  # keep rejected drafts for diagnosis
                        (outdir / f"{packet['id']}.rejected-{lane.replace(':','-')}.md").write_text(res["content"])
                    if ok:
                        (outdir / f"{packet['id']}.md").write_text(
                            f"# {packet['id']} {packet['title']}\n"
                            f"lane={lane} model={res['model']} "
                            f"secs={res['secs']}\n\n{res['content']}\n")
                        return {"packet": packet["id"], "title": packet["title"],
                                "winner": lane, "attempts": attempts,
                                "wall_secs": round(time.time() - started, 2),
                                "accepted": True}
                except Exception as e:
                    attempts.append({"lane": lane, "error": str(e)[:300],
                                     "ok": False})
            if not pending and idx < len(lanes):
                launch(idx); idx += 1
                pending = {f for f in futs if not f.done()}
    return {"packet": packet["id"], "title": packet["title"],
            "winner": None, "attempts": attempts,
            "wall_secs": round(time.time() - started, 2),
            "accepted": False,
            "fallback": "Muse subagent builder packet (brief in packets.json)"}

def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("packetize"); p.add_argument("--count", type=int, default=50)
    p.add_argument("--out", default="packets.json")
    p = sub.add_parser("run"); p.add_argument("--packets", default="packets.json")
    p.add_argument("--lanes", default="kono:free:fast,kono:free:auto,kono:free:smart")
    p.add_argument("--concurrency", type=int, default=3)  # KONO lanes share one provider pool: 8x3 hedged = exhaustion (probed)
    p.add_argument("--hedge-after", type=float, default=9999)  # lanes share pool; hedge only via fallback on failure
    p.add_argument("--timeout", type=float, default=300)
    p.add_argument("--out", default="results")
    p = sub.add_parser("probe")
    p.add_argument("--lanes", default="kono:free:fast,kono:free:auto,nokey:free:code")
    p = sub.add_parser("report"); p.add_argument("--results", default="results")
    p = sub.add_parser("lanes")  # list provider registry + status
    a = ap.parse_args()

    if a.cmd == "lanes":
        for prov in REGISTRY["providers"]:
            print(f"{prov['slug']:24} {prov['status']:22} "
                  f"cap={prov['concurrency_cap']} {prov['models'][0]}")
        print("auto:", ",".join(auto_lanes()))
    elif a.cmd == "packetize":
        pk = parse_incomplete(a.count)
        Path(a.out).write_text(json.dumps(
            [{**x, "brief": brief(x)} for x in pk], indent=1))
        print(f"{len(pk)} packets -> {a.out} (disjoint owned files; "
              f"muse builders take briefs directly)")
    elif a.cmd == "probe":
        task = ("Write Rust: pub fn clamp_count(n: usize, max: usize) "
                "-> usize { min } plus one #[test]. Code only.")
        with cf.ThreadPoolExecutor(max_workers=8) as ex:
            futs = {ex.submit(lane_call, l, task, 240): l
                    for l in a.lanes.split(",")}
            for f in cf.as_completed(futs):
                try:
                    r = f.result()
                    print(f"{futs[f]}: OK {r['secs']}s model={r['model']} "
                          f"provider={r['provider']} chars={len(r['content'])}")
                except Exception as e:
                    print(f"{futs[f]}: FAIL {str(e)[:220]}")
    elif a.cmd == "run":
        packets = json.loads(Path(a.packets).read_text())
        lanes = auto_lanes() if a.lanes == "auto" else a.lanes.split(",")
        outdir = Path(a.out); outdir.mkdir(parents=True, exist_ok=True)
        t0, results = time.time(), []
        # 429 discipline: cap concurrency, stagger starts ~2s (KONO rule)
        with cf.ThreadPoolExecutor(max_workers=a.concurrency) as ex:
            futs = []
            for i, pk in enumerate(packets):
                futs.append(ex.submit(run_packet, pk, lanes,
                                      a.hedge_after, a.timeout, outdir))
                if i + 1 < len(packets): time.sleep(2)
            for f in cf.as_completed(futs):
                r = f.result(); results.append(r)
                print(f"{r['packet']} accepted={r['accepted']} "
                      f"winner={r['winner']} wall={r['wall_secs']}s")
        wall = time.time() - t0
        acc = sum(r["accepted"] for r in results)
        summary = {"packets": len(results), "accepted": acc,
                   "wall_secs": round(wall, 1),
                   "accepted_per_hour": round(acc / wall * 3600, 1) if wall else 0,
                   "results": results}
        (outdir / "summary.json").write_text(json.dumps(summary, indent=1))
        with open(ROOT / "tools/multi-ai/lane-ledger.jsonl", "a") as fh:
            fh.write(json.dumps({k: summary[k] for k in
                ("packets", "accepted", "wall_secs", "accepted_per_hour")}) + "\n")
        print(json.dumps({k: summary[k] for k in
              ("packets", "accepted", "wall_secs", "accepted_per_hour")}))
    elif a.cmd == "report":
        s = json.loads((Path(a.results) / "summary.json").read_text())
        print(f"packets={s['packets']} accepted={s['accepted']} "
              f"wall={s['wall_secs']}s rate={s['accepted_per_hour']}/h")
        lanes = {}
        for r in s["results"]:
            for at in r["attempts"]:
                l = lanes.setdefault(at["lane"], {"tried": 0, "won": 0})
                l["tried"] += 1
                if r["winner"] == at["lane"]: l["won"] += 1
        for lane, v in lanes.items(): print(lane, v)

if __name__ == "__main__":
    main()
