#!/usr/bin/env python3
"""replay.py <new ros-madair-mcp> <out dir> [--signed <dir> <key>] [run ...]

Replay the logged calls of the blind re-run (`rm-bench-data/blind-rerun/runs/
<run>/calls.jsonl`, written by `kb.py`) against another server binary, one
server process per call exactly as `kb.py` made them, and compare each answer
with the logged one. No model is in the loop: the calls are the ones the
participants made, in their order, so what is measured is what the SAME
questions would have cost and returned.

A run that used `--memory` is replayed into a fresh memory directory seeded
with the logged run's `layer.json` (the id namespace), so the ids of
remembered tiles and records are the logged ones and later calls that name
them still do.

The logged heads are unsigned (all but `city`), and a server never abbreviates
the `source` of a layer that is not verified. `--signed <dir> <key>` replays
against SIGNED copies of the same heads instead: every `--layer` under the
blind-rerun directory is copied to <dir> and signed with <key> (made if
absent) by the `ros-madair-emit` beside the server binary, and a memory layer
is signed with the same key. The answers are the same; what changes is that
the stack is verified, as a published one is.

Writes <out>/<run>.calls.jsonl (the new answers), <out>/replay.json and
<out>/replay.md.
"""
import collections, json, os, re, shutil, subprocess, sys, time

B = "/home/philtweir/Cód/Oscailte/magic/rm-bench-data/blind-rerun"
RUNS = [("a-sonnet-vec", 30), ("b-sonnet-plain", 30), ("c-haiku-vec", 30),
        ("g-sonnet", 24), ("h-haiku", 24), ("i-sonnet2", 24), ("k-sonnet-cairn", 8)]
# Keys whose value differs from call to call for no reason of substance.
VOLATILE = {"ms", "at"}


def call(binp, args, tool, arguments):
    msgs = [{"jsonrpc": "2.0", "id": 1, "method": "initialize",
             "params": {"protocolVersion": "2025-06-18", "capabilities": {}}},
            {"jsonrpc": "2.0", "method": "notifications/initialized"}]
    if tool == "tools":
        msgs.append({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})
    else:
        msgs.append({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                     "params": {"name": tool, "arguments": arguments}})
    t0 = time.time()
    p = subprocess.run([binp] + args, input="\n".join(json.dumps(m) for m in msgs) + "\n",
                       capture_output=True, text=True)
    ms = round((time.time() - t0) * 1000)
    out = init = None
    for line in p.stdout.splitlines():
        try:
            d = json.loads(line)
        except Exception:
            continue
        if d.get("id") == 2:
            out = d
        if d.get("id") == 1:
            init = d
    if out is None:
        return None, True, ms, p.stderr[-2000:], init
    res = out.get("result", out.get("error"))
    text = res["content"][0]["text"] if isinstance(res, dict) and res.get("content") else json.dumps(res, ensure_ascii=False)
    is_error = bool(isinstance(res, dict) and res.get("isError")) or "error" in out
    return text, is_error, ms, p.stderr[-2000:], init


def server_ms(stderr):
    m = re.findall(r"(?:ok|refused) in (\d+) ms", stderr or "")
    return int(m[-1]) if m else None


def parse(text):
    try:
        return json.loads(text)
    except Exception:
        return None


def boiler(v):
    """Bytes of the top-level `source` and `semantic` blocks of an answer."""
    if not isinstance(v, dict):
        return 0
    return sum(len(json.dumps({k: v[k]}, ensure_ascii=False, separators=(",", ":"))) - 1
               for k in ("source", "semantic") if k in v)


def strip(v):
    if isinstance(v, dict):
        return {k: strip(x) for k, x in v.items() if k not in VOLATILE}
    if isinstance(v, list):
        return [strip(x) for x in v]
    return v


def diff(a, b, path="", out=None, depth=0):
    """Paths at which two answers differ: '+path' only in the new, '-path' only
    in the old, '~path' a different value. List indices are folded to []."""
    out = [] if out is None else out
    if isinstance(a, dict) and isinstance(b, dict):
        for k in sorted(set(a) | set(b)):
            p = f"{path}.{k}" if path else k
            if k not in a:
                out.append("+" + p)
            elif k not in b:
                out.append("-" + p)
            else:
                diff(a[k], b[k], p, out, depth + 1)
    elif isinstance(a, list) and isinstance(b, list):
        if len(a) != len(b):
            out.append(f"~{path}[] ({len(a)} → {len(b)} entries)")
        for x, y in zip(a, b):
            diff(x, y, path + "[]", out, depth + 1)
    elif a != b:
        out.append("~" + path)
    return out


def outcome(text, is_error):
    """What kind of answer it is, and the figure a caller would quote."""
    v = parse(text) if text else None
    if is_error or not isinstance(v, dict):
        return "error", (v or {}).get("error", text)[:160] if isinstance(v, dict) else str(text)[:160]
    if v.get("status") == "needs_choice":
        return "needs_choice", [(s.get("slot"), s.get("status"), len(s.get("candidates", []))) for s in v.get("needs_choice", [])]
    if "count" in v:
        return "ok", {"count": v["count"]}
    if "status" in v:
        return "ok", {"status": v["status"], "candidates": len(v.get("candidates", []))}
    return "ok", None


def main():
    if len(sys.argv) < 3:
        print(__doc__)
        sys.exit(2)
    binp, out = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
    rest = sys.argv[3:]
    signed = key = None
    if rest[:1] == ["--signed"]:
        signed, key, rest = os.path.abspath(rest[1]), os.path.abspath(rest[2]), rest[3:]
    want = set(rest)
    os.makedirs(out, exist_ok=True)
    copies = {}

    def signed_copy(layer):
        """A signed copy of `layer` under <signed>, made once."""
        if os.path.exists(os.path.join(layer, "attestations.json")):
            return layer  # already signed (`city`)
        if layer not in copies:
            to = os.path.join(signed, os.path.relpath(layer, B))
            shutil.rmtree(to, ignore_errors=True)
            shutil.copytree(layer, to)
            emit = os.path.join(os.path.dirname(binp), "ros-madair-emit")
            subprocess.run([emit, "sign", to, key], check=True, capture_output=True)
            copies[layer] = to
        return copies[layer]

    table, lines = [], []
    for run, nq in RUNS:
        if want and run not in want:
            continue
        cfg = json.load(open(f"{B}/runs/{run}/.cfg.json"))
        bases = {}
        for base, args in cfg["bases"].items():
            args = list(args)
            if "--memory" in args:
                i = args.index("--memory")
                old, new = args[i + 1], f"{out}/{run}.memory"
                shutil.rmtree(new, ignore_errors=True)
                os.makedirs(new)
                shutil.copy(os.path.join(old, "layer.json"), new)
                args[i + 1] = new
                if signed:
                    args += ["--memory-key", key]
            if signed:
                for i, a in enumerate(args[:-1]):
                    if a == "--layer" and args[i + 1].startswith(B + "/"):
                        args[i + 1] = signed_copy(args[i + 1])
            bases[base] = args
        logged = [json.loads(l) for l in open(f"{B}/runs/{run}/calls.jsonl")]
        rows, changed = [], []
        with open(f"{out}/{run}.calls.jsonl", "w") as f:
            for n, r in enumerate(logged):
                text, is_error, ms, stderr, init = call(binp, bases[r["base"]], r["tool"], r["arguments"])
                rec = {"n": n, "base": r["base"], "tool": r["tool"], "arguments": r["arguments"], "ms": ms,
                       "is_error": is_error, "result": text, "stderr": stderr}
                if r["tool"] == "tools" and init:
                    rec["instructions"] = init["result"].get("instructions", "")
                f.write(json.dumps(rec, ensure_ascii=False) + "\n")
                rows.append((r, rec))
        q = [(a, b) for a, b in rows if a["tool"] != "tools"]
        before = sum(len(a.get("result") or "") for a, _ in q)
        after = sum(len(b.get("result") or "") for _, b in q)
        boiler_before = sum(boiler(parse(a.get("result") or "")) for a, _ in q)
        boiler_after = sum(boiler(parse(b.get("result") or "")) for _, b in q)
        tl_before = max([len(a.get("result") or "") for a, _ in rows if a["tool"] == "tools"] or [0])
        tl_after = max([len(b.get("result") or "") for _, b in rows if b["tool"] == "tools"] or [0])
        ins_after = max([len(b.get("instructions") or "") for _, b in rows if b["tool"] == "tools"] or [0])
        kinds = collections.Counter()
        added = collections.Counter()
        for a, b in q:
            ka, fa = outcome(a.get("result"), a.get("is_error"))
            kb, fb = outcome(b.get("result"), b.get("is_error"))
            va, vb = parse(a.get("result") or ""), parse(b.get("result") or "")
            body = lambda v: strip({k: x for k, x in v.items() if k not in ("source", "semantic")}) if isinstance(v, dict) else v
            d = diff(body(va), body(vb)) if isinstance(va, dict) and isinstance(vb, dict) else ([] if va == vb else ["~"])
            if ka != kb or fa != fb:
                kinds["outcome changed"] += 1
                changed.append({"n": b["n"], "tool": a["tool"], "arguments": a["arguments"], "before": [ka, fa], "after": [kb, fb]})
            elif d:
                kinds["same outcome, answer differs"] += 1
                for p in d:
                    added[re.sub(r" \(.*\)$", "", p)] += 1
            else:
                kinds["same answer"] += 1
        sms_b = [x for x in (server_ms(a.get("stderr")) for a, _ in q) if x is not None]
        sms_a = [x for x in (server_ms(b.get("stderr")) for _, b in q) if x is not None]
        med = lambda xs: sorted(xs)[len(xs) // 2] if xs else None
        row = {"run": run, "questions": nq, "calls": len(q),
               "bytes_before": before, "bytes_after": after,
               "bytes_per_q_before": round(before / nq), "bytes_per_q_after": round(after / nq),
               "source_semantic_before": boiler_before, "source_semantic_after": boiler_after,
               "source_semantic_share_before": round(100 * boiler_before / before, 1) if before else 0,
               "source_semantic_share_after": round(100 * boiler_after / after, 1) if after else 0,
               "tools_list_before": tl_before, "tools_list_after": tl_after, "instructions_after": ins_after,
               "server_ms_median_before": med(sms_b), "server_ms_median_after": med(sms_a),
               "answers": dict(kinds), "differing_paths": dict(added.most_common(40)), "outcome_changed": changed}
        table.append(row)
        print(json.dumps({k: v for k, v in row.items() if k not in ("differing_paths", "outcome_changed")}, ensure_ascii=False), flush=True)
    json.dump(table, open(f"{out}/replay.json", "w"), indent=1, ensure_ascii=False)
    lines.append("| run | questions | calls | bytes / question before | after | change | source+semantic share before | after | tools/list before | after | same answer | differs, same outcome | outcome changed |")
    lines.append("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
    for r in table:
        a = r["answers"]
        lines.append(f"| {r['run']} | {r['questions']} | {r['calls']} | {r['bytes_per_q_before']:,} | {r['bytes_per_q_after']:,} | "
                     f"{100 * (r['bytes_after'] - r['bytes_before']) / r['bytes_before']:+.0f}% | {r['source_semantic_share_before']}% | "
                     f"{r['source_semantic_share_after']}% | {r['tools_list_before']:,} | {r['tools_list_after']:,} | "
                     f"{a.get('same answer', 0)} | {a.get('same outcome, answer differs', 0)} | {a.get('outcome changed', 0)} |")
    open(f"{out}/replay.md", "w").write("\n".join(lines) + "\n")
    print("\n".join(lines))


main()
