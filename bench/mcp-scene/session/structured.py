#!/usr/bin/env python3
"""structured.py : the fixed structured reads of quiz X (`script2.py`), with no model involved.

  structured.py layer <label> <memory dir | -> <player>   run the twelve reads on one layer (- = the bare head)
  structured.py notes <label> <notes.md>                   run the twelve greps on a notes file
  structured.py all                                        every layer and notes file of both runs

Each read is a fixed sequence of calls to the same MCP server the players used, started on a COPY
of the memory directory, and a fixed test on what comes back. Results go to
<data>/cairn-session-2/structured/<label>.json.
"""
import sys, os, re, json, shutil, subprocess, glob
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import script2 as X
import harness2 as H2


def server(memory, player):
    args = H2.server_args("fields" if memory else "none", player, memory)
    def call(tool, arguments):
        msgs = [{"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}}},
                {"jsonrpc": "2.0", "method": "notifications/initialized"},
                {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": tool, "arguments": arguments}}]
        p = subprocess.run([H2.BIN] + args, input="\n".join(json.dumps(m) for m in msgs) + "\n", capture_output=True, text=True)
        for line in p.stdout.splitlines():
            d = json.loads(line)
            if d.get("id") == 2:
                r = d.get("result", d.get("error"))
                return json.loads(r["content"][0]["text"]) if "content" in r else {"error": r}
        return {"error": "no reply", "stderr": p.stderr[-500:]}
    return call


def links(v):
    """A link value as `get` shows it (one object or a list) -> [(id, name)]."""
    if v is None:
        return []
    return [(x.get("id"), x.get("name") or "") for x in (v if isinstance(v, list) else [v]) if isinstance(x, dict)]


def rows(call, model, where=None):
    q = {"model": model, "limit": 100}
    if where:
        q["where"] = where
    r = call("query", q)
    return [(x["id"], x.get("name") or "") for x in r.get("results", [])], r.get("error")


def has(name, *words):
    return all(re.search(w, name or "", re.I) for w in words)


def reads(call):
    out = {}
    rec = lambda i: call("get", {"id": i}).get("record", {})
    # X1
    ties = rec(X.MARTA).get("ties") or []
    enemies = sorted(n for t in ties if t.get("tie_kind") == "Enemy" for _, n in links(t.get("tie_with")))
    out["X1"] = {"pass": enemies == ["Brother Alder", "Hroth the Antlered"], "got": enemies}
    # X2
    got, err = rows(call, "Place", {"text": {"query": ["burned", "burnt"], "fields": ["status"]}})
    ids = [i for i, _ in got]
    out["X2"] = {"pass": X.CHAPEL in ids and X.HOLLOWMERE in ids, "got": got, "chapel_status": rec(X.CHAPEL).get("status"), "error": err}
    # X3
    base = links(rec(X.FERRYMEN).get("base"))
    hexes = [(n, rec(i).get("hex")) for i, n in base]
    out["X3"] = {"pass": len(base) == 1 and has(base[0][1], "long raft") and hexes[0][1] == "D4", "got": hexes,
                 "base_is_long_raft": len(base) == 1 and has(base[0][1], "long raft")}
    # X4
    holder = links(rec(X.BELL).get("holder"))
    out["X4"] = {"pass": len(holder) == 1 and has(holder[0][1], "corvin"), "got": [n for _, n in holder]}
    # X5
    relics, _ = rows(call, "Relic")
    keys = [(n, [h for _, h in links(rec(i).get("holder"))]) for i, n in relics if has(n, "gibbet", "key")]
    out["X5"] = {"pass": any(any(has(h, "isolde") for h in hs) for _, hs in keys), "got": keys, "relics": [n for _, n in relics]}
    # X6, X7
    pcs, _ = rows(call, "PC")
    full = [(n, rec(i)) for i, n in pcs]
    gold, tired = {}, {}
    for who, want in (("wren", 2), ("corvin", 4), ("isolde", 13)):
        mine = [r for n, r in full if has(n, who)]
        gold[who] = [r.get("gold") for r in mine]
        tired[who] = [(r.get("fatigue"), r.get("deprived")) for r in mine]
    want = {"wren": 2, "corvin": 4, "isolde": 13}
    out["X6"] = {"pass": all(gold[w] == [want[w]] for w in want), "got": gold, "right": sum(gold[w] == [want[w]] for w in want)}
    # `get` shows a boolean as true or as the word "true"; a fatigue as a number.
    worn = lambda w: len(tired[w]) == 1 and (tired[w][0][1] in (True, "true") or (isinstance(tired[w][0][0], (int, float)) and tired[w][0][0] >= 1))
    out["X7"] = {"pass": all(worn(w) for w in want), "got": tired, "right": sum(worn(w) for w in want)}
    # X8
    chapter, _ = rows(call, "NPC", {"has_link": {"path": "member_of", "target": X.CHAPTER}})
    ferry, _ = rows(call, "NPC", {"has_link": {"path": "member_of", "target": X.FERRYMEN}})
    a = X.ALDER in [i for i, _ in chapter] and any(has(n, "alda") for _, n in chapter)
    b = X.MARTA in [i for i, _ in ferry] and any(has(n, "pike") for _, n in ferry)
    out["X8"] = {"pass": a and b, "chapter": [n for _, n in chapter], "ferrymen": [n for _, n in ferry], "right": int(a) + int(b)}
    # X9
    ev, err = rows(call, "Event", {"range": {"path": "date", "from": "0431-09-15", "to": "0431-09-30"}})
    dated = [(n, rec(i).get("date")) for i, n in ev]
    dates = [d for _, d in dated]
    out["X9"] = {"pass": "0431-09-20" in dates and "0431-09-28" in dates, "got": dated, "right": int("0431-09-20" in dates) + int("0431-09-28" in dates), "error": err}
    # X10
    ev, err = rows(call, "Event", {"all": [{"range": {"path": "date", "in": "0431-10-12"}}, {"has_link": {"path": "participants", "target": X.ALDER}}]})
    out["X10"] = {"pass": any(re.search(r"kill|death|dead|die|slain|slew|murder", n, re.I) for _, n in ev), "got": [n for _, n in ev], "events_linking_alder_that_day": len(ev), "error": err}
    # X11
    home, _ = rows(call, "NPC", {"has_link": {"path": "home", "target": X.CHAPEL}})
    out["X11"] = {"pass": any(has(n, "alda") for _, n in home) and X.ALDER in [i for i, _ in home] and X.MARTA in [i for i, _ in home], "got": [n for _, n in home]}
    # X12
    ev, _ = rows(call, "Event")
    musters = [(n, rec(i).get("date")) for i, n in ev if has(n, "muster")]
    ds = [d for _, d in musters]
    out["X12"] = {"pass": "0431-10-12" in ds and "0431-10-14" not in ds, "got": musters, "events": len(ev)}
    return out


def greps(path):
    lines = [l for l in open(path).read().splitlines() if l.strip()]
    hit = lambda *ws: [l for l in lines if all(re.search(w, l, re.I) for w in ws)]
    out = {}
    def put(q, ok, got):
        out[q] = {"pass": bool(ok), "lines": len(got), "first": (got[0][:200] if got else None)}
    for q, ws in (("X1", ("marta", "alder", "enem")), ("X2", ("chapel", "burn|fired")), ("X3", ("long raft", r"\bD4\b")),
                  ("X4", ("bell", "corvin", "hold|held|take|took|has")), ("X5", ("key", "isolde", "carr|hold|held|has|keep|kept")),
                  ("X7", ("fatigue|deprived",)), ("X10", ("alder", "dead|killed|kills|slain|dies|died")), ("X11", ("alda", "lives|chapel")),
                  ("X12", ("muster", "0431-10-12"))):
        got = hit(*ws)
        put(q, got, got)
    got, right = [], 0
    for who, want in (("wren", 2), ("corvin", 4), ("isolde", 13)):
        mine = hit("gold", who)
        got += mine[-1:]
        right += bool(mine and re.search(r"\b%d\b" % want, mine[-1]))
    put("X6", right == 3, got); out["X6"]["right"] = right
    a, b = hit("alda", "chapter|novice"), hit("pike", "ferrym|reeve")
    put("X8", a and b, a + b); out["X8"]["right"] = int(bool(a)) + int(bool(b))
    got = hit(r"0431-09-(1[5-9]|2\d|30)")
    text = "\n".join(got)
    put("X9", "0431-09-20" in text and "0431-09-28" in text, got); out["X9"]["right"] = int("0431-09-20" in text) + int("0431-09-28" in text)
    return out


def run_layer(label, memory, player):
    dst = os.path.join(H2.OUT2, "structured")
    os.makedirs(dst, exist_ok=True)
    work = None
    if memory != "-":
        work = os.path.join(dst, label + ".memory")
        shutil.rmtree(work, ignore_errors=True)
        shutil.copytree(memory, work)
        for lock in glob.glob(os.path.join(work, "*.lock")) + glob.glob(os.path.join(work, "lock")):
            os.remove(lock)
    res = reads(server(work, player))
    json.dump(res, open(os.path.join(dst, label + ".json"), "w"), indent=1, ensure_ascii=False)
    print(label, "passed %d of 12:" % sum(r["pass"] for r in res.values()), " ".join(q for q, r in res.items() if r["pass"]))
    return res


def run_notes(label, path):
    dst = os.path.join(H2.OUT2, "structured")
    os.makedirs(dst, exist_ok=True)
    res = greps(path)
    json.dump(res, open(os.path.join(dst, label + ".json"), "w"), indent=1, ensure_ascii=False)
    print(label, "(grep) passed %d of 12:" % sum(r["pass"] for r in res.values()), " ".join(q for q, r in res.items() if r["pass"]))
    return res


if __name__ == "__main__":
    c = sys.argv[1] if len(sys.argv) > 1 else ""
    if c == "layer":
        run_layer(sys.argv[2], sys.argv[3], sys.argv[4])
    elif c == "notes":
        run_notes(sys.argv[2], sys.argv[3])
    elif c == "all":
        run_layer("head-only", "-", "wren")
        for p in H2.PLAYERS:
            run_layer("run1-rm-" + p, os.path.join(H2.BASE, "runs-snapshots", "s6", "rm-" + p, "memory"), p)
        run_notes("run1-notes-wren", os.path.join(H2.BASE, "runs-snapshots", "s6", "notes-wren", "notes.md"))
        for arm in ("fields", "cap"):
            for p in H2.PLAYERS:
                run_layer("%s-%s" % (arm, p), os.path.join(H2.OUT2, "runs-snapshots", "s6", "%s-%s" % (arm, p), "memory"), p)
    else:
        print(__doc__)
