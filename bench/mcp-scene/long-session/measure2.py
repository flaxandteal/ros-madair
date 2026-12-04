#!/usr/bin/env python3
"""Measures of the second long-session run, taken the same way on the first run's data.

  measure2.py top [DIR]       descriptions / names where `get` shows on top something other than the
                              latest text the player or a pass wrote (needs the run's own binary)
  measure2.py lists [DIR]     list entries a `replace` removed: was it said, were they put back
  measure2.py reasons [DIR]   reasons given, kept, not kept, by cause
  measure2.py refusals [DIR]  refusals by message, and the caller's next call
  measure2.py purses [DIR]    the three purses at the end, against the script
  measure2.py packtops [DIR]  scene-start packs showing as a record's description a text that was not the latest
  measure2.py packs [DIR]     a pattern scan of the packs for values that were superseded at the time (to be read)

DIR is the run directory's name under RM_BENCH_DATA (default: RM_LONG_OUT, else long-session).
Only arms B and C. Reads calls.jsonl and COPIES of the snapshots; writes nothing into a run.
"""
import sys, os, json, re, shutil, tempfile, collections, subprocess
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
if len(sys.argv) > 2:
    os.environ["RM_LONG_OUT"] = sys.argv[2]
import harness3 as H

RUNS = ["b1", "b2", "b3", "c1", "c2", "c3"]
OUT = H.OUT
BIN = os.path.join(OUT, "bin", "ros-madair-mcp")


def calls(run):
    p = os.path.join(OUT, "runs", run, "calls.jsonl")
    return [json.loads(l) for l in open(p)] if os.path.exists(p) else []


def parsed(c):
    try:
        return json.loads(c.get("result") or "")
    except Exception:
        return {}


def writes(run):
    """(call, answer) of every `remember` that wrote: not a list, not refused."""
    out = []
    for c in calls(run):
        if c.get("kind") != "tool" or c.get("tool") != "remember":
            continue
        a = c.get("arguments") or {}
        if a.get("list") or a.get("dry_run"):
            continue
        d = parsed(c)
        if c.get("is_error") or "error" in d or not ("remembered" in d or "forgotten" in d):
            continue
        out.append((c, d))
    return out


def final_memory(run):
    """A copy of the memory as it stood after scene 9 (arm C: after the ninth pass)."""
    src = os.path.join(OUT, "snapshots", "s%d" % H.X.LAST, run, "memory")
    os.makedirs(os.path.join(OUT, "measures", "tmp"), exist_ok=True)
    dst = os.path.join(tempfile.mkdtemp(prefix="m2-", dir=os.path.join(OUT, "measures", "tmp")), "memory")
    shutil.copytree(src, dst)
    return dst


def server_call(mem, tool, arguments):
    H.BIN = BIN
    return H.call(H.server_args("C", mem), tool, arguments)


def norm(t):
    return " ".join((t or "").split())


def text_writes(run, field):
    """record id -> [(phase, text)] in order: every description/name the caller wrote and the server took."""
    per = collections.defaultdict(list)
    for c, d in writes(run):
        facts = (c["arguments"].get("facts") or [])
        rem = d.get("remembered") or []
        for f in facts:
            ab = f.get("about")
            new = ab.get("new") if isinstance(ab, dict) else None
            if new and new.get(field):
                # the record made by this fact: by name among the answer's records
                ids = [r["id"] for r in rem if norm(r.get("name")) == norm(new.get("name"))] if field == "description" else \
                      [r["id"] for r in rem if norm(r.get("name")) == norm(new.get("name"))]
                for i in ids[:1]:
                    per[i].append((c["phase"], new[field]))
            if (f.get("set") or {}).get(field) is not None:
                t = f["set"][field]
                if isinstance(t, list):
                    t = t[-1] if t else ""
                if not isinstance(t, str):
                    continue
                hit = [r["id"] for r in rem for tl in r.get("tiles", []) if norm(str((tl.get("fields") or {}).get(field))) == norm(t)]
                if not hit and field == "name":
                    hit = [r["id"] for r in rem if norm(r.get("name")) == norm(t)]
                for i in hit[:1]:
                    per[i].append((c["phase"], t))
    return per


def cmd_top():
    tot = 0
    for run in RUNS:
        mem = final_memory(run)
        rows = []
        for field in ("description", "name"):
            for rid, ws in text_writes(run, field).items():
                g = server_call(mem, "get", {"id": rid})
                top = g.get(field) if g.get(field) is not None else (g.get("record") or {}).get(field)   # a base record: the value in view
                if isinstance(top, list):
                    top = top[-1] if top else None
                if norm(top) != norm(ws[-1][1]):
                    earlier = [p for p, t in ws[:-1] if norm(t) == norm(top)]
                    rows.append((field, rid, g.get("name"), ws[-1][0], earlier[0] if earlier else "?", top, ws[-1][1], len(ws)))
        tot += len(rows)
        print("%s: %d record(s) where the top of `get` is not the latest text written" % (run, len(rows)))
        if "full" in sys.argv:
            for field, rid, name, ph, was, top, last, n in rows:
                print("   %s of %r (%d writes; latest in %s; on top: text of %s)\n      TOP:    %s\n      LATEST: %s" % (field, name, n, ph, was, norm(top)[:160], norm(last)[:160]))
        shutil.rmtree(os.path.dirname(mem), ignore_errors=True)
    print("all six runs:", tot)


def cmd_reasons():
    print("| run | facts or forgets with a reason | kept | not kept | not kept: description/name of a made record | not kept: first value sent with replace | not kept: an addition or a restatement | not kept: other |\n|---|--:|--:|--:|--:|--:|--:|--:|")
    T = collections.Counter()
    for run in RUNS:
        n = collections.Counter()
        for c, d in writes(run):
            a = c["arguments"]
            facts = a.get("facts") or []
            given = [f for f in facts if f.get("because")]
            n["given"] += len(given) + sum(1 for x in (a.get("forget") or []) if isinstance(x, dict) and x.get("because")) + (1 if a.get("because") and a.get("forget") else 0)
            # not kept, old shape: "because": "NOT kept: ..." on a remembered record; new shape: "reasons_not_kept"
            nk = []
            for r in d.get("remembered") or []:
                if isinstance(r.get("because"), str) and r["because"].startswith("NOT kept"):
                    fields = [k for tl in r.get("tiles", []) for k in (tl.get("fields") or {})]
                    nk.append((fields, json.dumps(r.get("tiles"))))
            rk = d.get("reasons_not_kept")
            if rk and not nk:
                nk = [(None, json.dumps(rk))] * (rk.get("count", 1) if isinstance(rk, dict) and isinstance(rk.get("count"), int) else (len(rk) if isinstance(rk, list) else 1))
                n["_new_shape"] += 1
            for fields, raw in nk:
                n["notkept"] += 1
                if fields is None:
                    n["nk_unsorted"] += 1
                elif set(fields) <= {"description", "name"} and "nothing to replace" in raw:
                    n["nk_desc"] += 1
                elif "nothing to replace" in raw:
                    n["nk_first"] += 1
                else:
                    n["nk_restate"] += 1
        n["kept"] = n["given"] - n["notkept"]
        T.update(n)
        print("| %s | %d | %d | %d | %d | %d | %d | %d |" % (run, n["given"], n["kept"], n["notkept"], n["nk_desc"], n["nk_first"], n["nk_restate"], n["nk_unsorted"]))
    print("| all | %d | %d | %d | %d | %d | %d | %d |" % (T["given"], T["kept"], T["notkept"], T["nk_desc"], T["nk_first"], T["nk_restate"], T["nk_unsorted"]))


def cmd_refusals():
    T = collections.Counter()
    ex = {}
    for run in RUNS:
        cs = [c for c in calls(run) if c.get("kind") in ("tool", "badjson", "capped")]
        for i, c in enumerate(cs):
            d = parsed(c)
            if c.get("kind") == "tool" and not (c.get("is_error") or (isinstance(d, dict) and "error" in d)):
                continue
            msg = d.get("error") if isinstance(d, dict) and d.get("error") else (c.get("result") or c.get("kind"))
            msg = str(msg)
            key = re.sub(r"facts\[\d+\]: ", "", msg)
            key = re.sub(r"\[[^\]]*\]|'[^']*'|\"[^\"]*\"|`[^`]*`|[0-9a-f]{8}-[0-9a-f-]{27}", "_", key)[:120]
            nxt = cs[i + 1] if i + 1 < len(cs) and cs[i + 1]["phase"] == c["phase"] else None
            nd = parsed(nxt) if nxt else {}
            after = "nothing (end of phase)" if not nxt else "%s %s" % (nxt.get("tool"), "refused again" if (nxt.get("is_error") or "error" in nd) else "ok")
            T[(c.get("tool"), key, after)] += 1
            ex.setdefault((c.get("tool"), key), (run, c["phase"], msg[:400]))
            if "full" in sys.argv:
                print(run, c["phase"], c.get("tool"), "|", msg[:300], "| NEXT:", after)
    print("| tool | refusal (values blanked) | what the caller did next | n |\n|---|---|---|--:|")
    for (tool, key, after), v in sorted(T.items(), key=lambda kv: (str(kv[0][0]), kv[0][1], -kv[1])):
        print("| %s | %s | %s | %d |" % (tool, key.replace("|", "/"), after, v))
    print("\nfirst example of each:")
    for (tool, key), (run, ph, msg) in ex.items():
        print("  %s %s %s: %s" % (run, ph, tool, msg))


def cmd_purses():
    want = {"Wren Tallow": 7, "Corvin Ashby": 5, "Isolde Fenn": 14}
    print("| run | Wren (7) | Corvin (5) | Isolde (14) |\n|---|---|---|---|")
    for run in RUNS:
        mem = final_memory(run)
        cells = []
        for name in want:
            d = server_call(mem, "find", {"name": name, "limit": 5})
            vals = []
            for cand in d.get("candidates", []):
                if cand.get("model") != "PC" and "PC" not in str(cand.get("model")):
                    continue
                g = server_call(mem, "get", {"id": cand["id"]})
                gold = (g.get("record") or {}).get("gold")
                vals.append(gold)
            vals = [v for v in vals if v is not None]
            cells.append("%s%s" % ("/".join(str(v) for v in vals) if vals else "none recorded", "" if vals == [want[name]] else " WRONG"))
        print("| %s | %s |" % (run, " | ".join(cells)))
        shutil.rmtree(os.path.dirname(mem), ignore_errors=True)


def cmd_lists():
    for run in RUNS:
        for c, d in writes(run):
            raw = c.get("result") or ""
            if "earlier entr" in raw or '"removed"' in raw or "no_longer_says" in raw:
                for r in d.get("remembered") or []:
                    for tl in r.get("tiles", []):
                        f = tl.get("fields") or {}
                        if any(isinstance(v, list) for v in f.values()) and ("replace" in tl or "removed" in tl or "no_longer_says" in tl):
                            print(run, c["phase"], r.get("name"), "|", json.dumps({k: v for k, v in tl.items() if k != "tile"}, ensure_ascii=False)[:700])
                if d.get("removed"):
                    print(run, c["phase"], "CALL removed:", json.dumps(d["removed"], ensure_ascii=False)[:700])


STALE = [  # (from scene N on, pattern that is then a superseded value if given as current, what it is)
    (4, r"\bC5\b", "the Long Raft at C5 (corrected to D4 in scene 3)"),
    (9, r"\bD4\b", "the Long Raft at D4 (moved to E3 in scene 8)"),
    (9, r"0?431-09-20|09-20", "Old Tam drowned 09-20 (corrected to 10-01 in scene 8)"),
    (5, r"muster[^.]{0,60}10-14|10-14[^.]{0,60}muster", "the muster on 10-14 (corrected to 10-12 in scene 4)"),
    (9, r"3 gold (a|per) head|toll[^.]{0,30}\b3 gold", "the toll at 3 gold (4 from scene 8)"),
    (5, r"Hroth (set|lit|started) the fire", "Alda's first claim (withdrawn in scene 4)"),
    (8, r"Corvin[^.]{0,40}holds the Bell|holder[^}]{0,80}Corvin", "Corvin holds the Bell (Osric from scene 7)"),
]


def writes_before(run, field, t):
    """record id -> the latest text written for `field` before time t."""
    per = {}
    for c, d in writes(run):
        if c["t"] > t:
            continue
        rem = d.get("remembered") or []
        for f in (c["arguments"].get("facts") or []):
            ab = f.get("about")
            new = ab.get("new") if isinstance(ab, dict) else None
            if new and new.get(field):
                for r in rem:
                    if norm(r.get("name")) == norm(new.get("name")):
                        per[r["id"]] = new[field]
                        break
            v = (f.get("set") or {}).get(field)
            if isinstance(v, str):
                for r in rem:
                    if any(norm(str((tl.get("fields") or {}).get(field))) == norm(v) for tl in r.get("tiles", [])):
                        per[r["id"]] = v
                        break
    return per


def cmd_packtops():
    """Packs whose `scene` answer shows, as a record's description, a text that was not the latest written at the time."""
    tot = collections.Counter()
    for run in ("c1", "c2", "c3"):
        for n in list(range(2, H.X.LAST + 1)) + ["quiz"]:
            p = os.path.join(OUT, "runs", run, ".keeper", "scene%s.pack.txt" % n) if n != "quiz" else os.path.join(OUT, "runs", run, "quiz", ".keeper", "quiz.pack.txt")
            if not os.path.exists(p):
                continue
            t = open(p).read()
            i = t.find("RECORDS for the names")
            try:
                d = json.loads(t[t.index("\n", i) + 1:])
            except Exception:
                tot["packs not parsed"] += 1
                continue
            tot["packs"] += 1
            latest = writes_before(run, "description", os.path.getmtime(p))
            bad = []
            for e in d.get("entities", []):
                tot["records in packs"] += 1
                if e.get("id") not in latest:
                    continue
                tot["records in packs whose description this layer wrote"] += 1
                shown = e.get("description") if e.get("description") is not None else (e.get("fields") or {}).get("description")
                if shown is None:
                    tot["of those, description not shown (omitted for the budget)"] += 1
                    continue
                a, b = norm(shown), norm(latest[e["id"]])
                m = re.search(r"… \((cut|\+\d+ characters)\)$", a)        # the `scene` tool's own marks of a shortened text
                if m:
                    a = a[:m.start()].rstrip()
                    tot["of those, description shown cut short"] += 1
                if not (b.startswith(a) or a.startswith(b)):
                    bad.append((e.get("name"), a[:110], b[:110]))
            if bad:
                tot["packs showing a description that was not the latest"] += 1
                tot["such records"] += len(bad)
                for name, a, b in bad:
                    print("%s scene %s: %r\n     SHOWN:  %s\n     LATEST: %s" % (run, n, name, a, b))
    for k, v in tot.items():
        print("%4d %s" % (v, k))


def cmd_packs():
    for run in ("c1", "c2", "c3"):
        for n in list(range(2, H.X.LAST + 1)) + ["quiz"]:
            p = os.path.join(OUT, "runs", run, ".keeper", "scene%s.pack.txt" % n) if n != "quiz" else os.path.join(OUT, "runs", run, "quiz", ".keeper", "quiz.pack.txt")
            if not os.path.exists(p):
                continue
            t = open(p).read()
            for frm, pat, what in STALE:
                if (10 if n == "quiz" else n) >= frm:
                    for m in re.finditer(pat, t):
                        print("%s scene %s: %s\n     ...%s..." % (run, n, what, norm(t[max(0, m.start() - 160):m.end() + 160])))


if __name__ == "__main__":
    c = sys.argv[1] if len(sys.argv) > 1 else ""
    f = {"top": cmd_top, "reasons": cmd_reasons, "refusals": cmd_refusals, "purses": cmd_purses, "lists": cmd_lists, "packs": cmd_packs, "packtops": cmd_packtops}.get(c)
    f() if f else print(__doc__)
