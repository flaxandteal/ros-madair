#!/usr/bin/env python3
"""analyze2.py : the second run's raw material (`harness2.py`), beside the first run's.

  analyze2.py acts [scene] | quiz K | cost | tier | transcripts DIR    as analyze.py, on the second run's arms
  analyze2.py quizx                 every quiz X answer beside the ledger's (both arms, the first run's layers, its notes)
  analyze2.py refusals              every refused `remember`, by kind, per run
  analyze2.py audit [full] [N]      each layer after scene N (default 6), from its journal: what is in which field
  analyze2.py shape                 for each ledger topic, the (model, field) each player's layer holds it in
  analyze2.py timing                calls and bytes per beat, wall and server time of `remember` and `scene`
  analyze2.py smuggle               strings over the cap that reached a layer (names, and anything else)

Runs: fields-* and cap-* (second run, under cairn-session-2); run1-rm-* are the first run's RM players.
"""
import sys, os, json, re, glob, collections, statistics, types
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import script as S, script2 as X, harness as H, harness2 as H2

RUNS2 = ["%s-%s" % (a, p) for a in ("fields", "cap") for p in H2.PLAYERS]
RUNS1 = ["rm-" + p for p in H2.PLAYERS]


def first_run_module():
    import analyze
    return analyze


def second_run_module():
    """analyze.py, pointed at the second run's directories."""
    src = open(os.path.join(HERE, "analyze.py")).read().replace("/cairn-session/", "/cairn-session-2/").replace('"cairn-session/"', '"cairn-session-2/"')
    m = types.ModuleType("analyze_second")
    m.__file__ = os.path.join(HERE, "analyze.py")
    h = types.SimpleNamespace(**{k: getattr(H, k) for k in dir(H) if not k.startswith("__")})
    h.RUNS, h.OUT, h.SUITE = os.path.join(H2.OUT2, "runs"), H2.OUT2, "runs"
    code = compile(src.replace('if __name__ == "__main__":', 'if False:'), m.__file__, "exec")
    sys.modules["harness_second"] = h
    exec(code, m.__dict__)
    m.H = h
    m.ARMS = list(RUNS2)
    return m


def calls(run, sub=None):
    root = os.path.join(H2.OUT2, "runs") if not run.startswith("rm-") else os.path.join(H2.BASE, "runs")
    p = os.path.join(root, run, sub or "", "calls.jsonl")
    return [json.loads(l) for l in open(p)] if os.path.exists(p) else []


def journal(run, n=6):
    root = os.path.join(H2.OUT2, "runs-snapshots") if not run.startswith("rm-") else os.path.join(H2.BASE, "runs-snapshots")
    p = os.path.join(root, "s%d" % n, run, "memory", "journal.jsonl")
    live, ops = collections.OrderedDict(), collections.Counter()
    if not os.path.exists(p):
        return live, ops
    for l in open(p):
        j = json.loads(l)
        ops[j["op"]] += 1
        if j["op"] == "fact":
            live[j["tile_id"]] = j
        elif j["op"] == "forget":
            for t in ([j.get("tile_id")] if j.get("tile_id") else j.get("tiles", j.get("tile_ids", []))):
                live.pop(t, None)
    return live, ops


MODELS = {}
def model_name(graph_id):
    if not MODELS:
        for f in glob.glob(os.path.join(H2.BASE, "graphs-player", "*.json")):
            g = json.load(open(f))
            g = g["graph"][0] if "graph" in g else g
            n = g["name"]
            MODELS[g["graphid"]] = n.get("en", n) if isinstance(n, dict) else n
    return MODELS.get(graph_id, graph_id[:8])


def flat(v):
    if isinstance(v, dict):
        return v.get("name") or v.get("label") or json.dumps(v, ensure_ascii=False)
    if isinstance(v, list):
        return "[" + ", ".join(str(flat(x)) for x in v) + "]"
    return v


def is_text(field, v):
    """A value that is free text: a string that is not a date and not a link or term (those are shown as objects or labels)."""
    return isinstance(v, str) and not re.fullmatch(r"\d{4}(-\d\d){0,2}", v)


TEXT_FIELDS = ("description", "when", "status", "left_off", "threads", "bond", "omen", "played_on", "created_when", "name", "hex",
               "attacks", "entries", "player", "scar_note", "names", "gear", "source", "quirk", "die", "columns", "damage", "recharge")


def audit(full=False, n=6, runs=None):
    for run in runs or (RUNS1 + RUNS2):
        live, ops = journal(run, n)
        if not ops:
            continue
        per = collections.Counter(); chars = collections.Counter(); recs = collections.OrderedDict()
        for t, j in live.items():
            if j.get("scaffold"):
                continue
            h = j.get("header") or {}
            for f, v in (j.get("shown") or {}).items():
                kind = "text" if f in TEXT_FIELDS and isinstance(v, str) else "structured"
                per[kind] += 1
                if kind == "text":
                    chars[f] += len(v)
                recs.setdefault((model_name(j["graph_id"]), h.get("name") or j["resource_id"][:8], bool(h.get("created"))), []).append((f, v, j.get("note")))
        made = {j["resource_id"]: (j.get("header") or {}) for j in live.values() if (j.get("header") or {}).get("created")}
        notes = [j.get("note") or "" for j in live.values()]
        print("\n== %s after scene %d: journal %s; live values %d on %d records (%d made by the player); structured %d; text values %d (%d chars: %s); "
              "notes %d (%d chars); descriptor text of made records %d chars; names of made records %d chars" % (
                  run, n, dict(ops), sum(per.values()), len(recs), len(made), per["structured"], per["text"], sum(chars.values()),
                  ", ".join("%s %d" % kv for kv in chars.most_common()), sum(1 for x in notes if x), sum(len(x) for x in notes),
                  sum(len(h.get("description") or "") for h in made.values()), sum(len(h.get("name") or "") for h in made.values())))
        for (model, name, created), fs in recs.items():
            if full:
                print("  [%s]%s %s" % (model, " NEW" if created else "", name))
                for f, v, note in fs:
                    print("      %s = %s%s" % (f, str(flat(v))[:500], ("   {note: %s}" % note[:160]) if note else ""))
            else:
                print("  [%s]%s %s: %s" % (model, " NEW" if created else "", name, ", ".join(sorted(set(f for f, _, _ in fs)))))
        if full:
            for h in made.values():
                if h.get("description"):
                    print("  descriptor of %s: %s" % (h.get("name"), h["description"][:500]))


def refusals():
    kinds = [("text cap", r"characters of free text"), ("name cap", r"a name may be at most"), ("single-valued, no replace", r"is single-valued and this record already has"),
             ("empty set", r"\"set\\?\" is empty"), ("term not in the vocabulary", r"vocabulary|not a term|nearest"), ("no such record / ambiguous name", r"no record '|is not one record"),
             ("entry not matched", r"no '.*' entry of this record|\"entry\\?\""), ("already exists", r"already exists"), ("wrong type for the field", r"field and takes"),
             ("unknown field", r"no field|needs_choice|unknown field"), ("date unreadable", r"cannot be read as a date")]
    for run in RUNS1 + RUNS2:
        rows = [r for r in calls(run) if r["kind"] == "tool" and r["tool"] == "remember"]
        bad = [r for r in rows if r.get("is_error")]
        c = collections.Counter()
        for r in bad:
            for k, rx in kinds:
                if re.search(rx, r.get("result") or ""):
                    c[k] += 1
                    break
            else:
                c["other"] += 1
                print("   other:", run, (r.get("result") or "")[:300])
        writes = [r for r in rows if not (r["arguments"] or {}).get("list")]
        choice = sum(1 for r in rows if not r.get("is_error") and "needs_choice" in (r.get("result") or "")[:200])
        print("%s: remember %d (lists %d, writes sent %d, refused %d, needs_choice %d): %s; bad JSON %d" % (
            run, len(rows), len(rows) - len(writes), len(writes), len(bad), choice, dict(c), sum(1 for r in calls(run) if r["kind"] == "badjson")))


def timing():
    print("| run | calls | per beat | tool bytes | per beat | remember that wrote: n, wall median / max ms, server median / max | scene: n, wall median / max, server median / max | wall per call median / p90 |")
    print("|---|---|---|---|---|---|---|---|")
    for run in RUNS1 + RUNS2:
        t = [r for r in calls(run) if r["kind"] == "tool"]
        if not t:
            continue
        def stat(rows, k):
            xs = [r[k] for r in rows if r.get(k) is not None]
            return "%d / %d" % (statistics.median(xs), max(xs)) if xs else "-"
        rem = [r for r in t if r["tool"] == "remember" and not r.get("is_error") and not (r["arguments"] or {}).get("list") and not (r["arguments"] or {}).get("dry_run")]
        sc = [r for r in t if r["tool"] == "scene" and not r.get("is_error")]
        wall = sorted(r["ms"] for r in t)
        print("| %s | %d | %.1f | %d | %.1f kB | %d, %s, %s | %d, %s, %s | %d / %d |" % (
            run, len(t), len(t) / 24, sum(r.get("bytes", 0) for r in t), sum(r.get("bytes", 0) for r in t) / 24 / 1000,
            len(rem), stat(rem, "ms"), stat(rem, "server_ms"), len(sc), stat(sc, "ms"), stat(sc, "server_ms"),
            statistics.median(wall), wall[min(len(wall) - 1, int(len(wall) * .9))]))
    print()
    for run in RUNS1 + RUNS2:
        t = [r for r in calls(run) if r["kind"] == "tool"]
        by = collections.Counter(r["tool"] for r in t)
        print("%s by tool: %s; `tools` reads: %d (%d bytes each)" % (run, ", ".join("%d %s" % (c, k) for k, c in by.most_common()),
              sum(1 for r in calls(run) if r["kind"] == "tools"), max([r.get("bytes", 0) for r in calls(run) if r["kind"] == "tools"] or [0])))
        for tool in ("scene", "find", "query", "get"):
            a = [r["server_ms"] for r in t if r["tool"] == tool and r["phase"] in ("scene1", "scene2") and r.get("server_ms") is not None]
            b = [r["server_ms"] for r in t if r["tool"] == tool and r["phase"] in ("scene5", "scene6") and r.get("server_ms") is not None]
            if a and b:
                print("    %s server ms: scenes 1-2 median %d (n=%d); scenes 5-6 median %d (n=%d)" % (tool, statistics.median(a), len(a), statistics.median(b), len(b)))


def quizx():
    runs = RUNS2 + ["run1-rm-" + p for p in H2.PLAYERS] + ["run1-notes-wren"]
    for qid, facts, text, truth, field, read, grep in X.XQUIZ:
        print("\n%s %s\n  TRUTH: %s" % (qid, text, truth))
        for run in runs:
            rows = [r for r in calls(run, "quizx") if r["kind"] == "answer" and r["q"] == qid]
            print("  %-16s %s" % (run, rows[-1]["text"] if rows else "(none)"))
    for run in runs:
        t = [r for r in calls(run, "quizx") if r["kind"] in ("tool", "notes")]
        print("%s quiz X: %d calls, %d bytes" % (run, len(t), sum(r.get("bytes", 0) for r in t)))


def smuggle(cap=10):
    """What a 10-character cap would call prose, wherever it sits in a layer after scene 6."""
    for run in RUNS1 + RUNS2:
        live, _ = journal(run)
        names = {}
        over = collections.Counter(); chars = collections.Counter()
        for j in live.values():
            h = j.get("header") or {}
            if h.get("created"):
                names[j["resource_id"]] = h.get("name") or ""
                if h.get("description"):
                    over["descriptor"] += len(h["description"]) > cap; chars["descriptor"] += len(h["description"])
            if j.get("note"):
                over["note"] += len(j["note"]) > cap; chars["note"] += len(j["note"])
            for f, v in (j.get("shown") or {}).items():
                if isinstance(v, str) and f in TEXT_FIELDS:
                    over["field " + f] += len(v) > cap; chars["field " + f] += len(v)
        long_names = sorted((n for n in names.values() if len(n) > 25), key=len, reverse=True)
        print("\n%s: records made %d, name chars %d (median %d, longest %d); over %d chars: %s; chars: %s" % (
            run, len(names), sum(map(len, names.values())), statistics.median(map(len, names.values())) if names else 0, max(map(len, names.values()), default=0),
            cap, dict(over), dict(chars)))
        for n in long_names[:40]:
            print("    %2d  %s" % (len(n), n))


if __name__ == "__main__":
    c = sys.argv[1] if len(sys.argv) > 1 else ""
    if c in ("acts", "quiz", "cost", "tier", "transcripts"):
        m = second_run_module()
        if c == "acts":
            m.acts(int(sys.argv[2]) if len(sys.argv) > 2 else None)
        elif c == "quiz":
            m.quiz(int(sys.argv[2]))
        elif c == "cost":
            m.cost()
        elif c == "tier":
            m.tier()
        else:
            m.transcripts(sys.argv[2])
    elif c == "quizx":
        quizx()
    elif c == "refusals":
        refusals()
    elif c == "audit":
        rest = sys.argv[2:]
        audit("full" in rest, int([a for a in rest if a.isdigit()][0]) if [a for a in rest if a.isdigit()] else 6,
              [a for a in rest if a not in ("full",) and not a.isdigit()] or None)
    elif c == "timing":
        timing()
    elif c == "smuggle":
        smuggle()
    else:
        print(__doc__)
