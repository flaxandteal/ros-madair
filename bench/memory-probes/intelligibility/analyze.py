#!/usr/bin/env python3
"""Reads what the readers left (calls.jsonl of every cell) and prints the raw material of RESULTS.md.

  analyze.py answers [CELL-PREFIX]   every answer beside the truth
  analyze.py byq SET [PART]          one question set, question by question, across cells
  analyze.py cost                    calls and tool-output bytes per cell and per question
  analyze.py tools                   which tools each cell called
  analyze.py tier                    scan every tool answer for the session test's withheld terms
  analyze.py transcripts DIR         model, tool calls and final message of each reader transcript (map.tsv in DIR)
  analyze.py tables                  the score tables from grades.json
"""
import sys, os, json, re, collections
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import probe as P
sys.path.insert(0, P.SESSION)
import analyze as A1                                         # the session test's sentinels

RUNS = os.path.join(P.OUT, "runs")


def calls(cid):
    p = os.path.join(RUNS, cid, "calls.jsonl")
    return [json.loads(l) for l in open(p)] if os.path.exists(p) else []


def answers(cid):
    out = {}
    for r in calls(cid):
        if r["kind"] == "answer":
            out[r["q"]] = r["text"]                          # a later answer to the same question replaces
    return out


def truth(cell):
    cid, part, layers, mode, model, qs, kinds = cell
    single = layers[0].split("-")[1] if len(layers) == 1 else None
    return P.questions(qs, single)


def cmd_answers(prefix=""):
    for cell in P.cells():
        if not cell[0].startswith(prefix):
            continue
        a = answers(cell[0])
        print("\n===== %s (%s; %s)" % (cell[0], " + ".join(cell[2]), cell[4]))
        for qid, text, t in truth(cell):
            print("%s. %s\n   TRUTH: %s\n   SAID:  %s" % (qid, text, t, a.get(qid, "(no answer)")))


def cmd_byq(qs, part=None):
    cs = [c for c in P.cells() if c[5] == qs and (part is None or c[1] == part)]
    for i, (qid, text, t) in enumerate(P.questions(qs)):
        print("\n##### %s. %s\n  TRUTH: %s" % (qid, text, t))
        for c in cs:
            tr = truth(c)[i][2]
            print("  [%s]%s %s" % (c[0], (" (truth here: %s)" % tr) if tr != t else "", answers(c[0]).get(qid, "(no answer)")))


def stats(cid):
    rs = calls(cid)
    tool = [r for r in rs if r["kind"] == "tool"]
    return {"calls": len(tool), "bytes": sum(r.get("bytes") or 0 for r in tool), "answers": len({r["q"] for r in rs if r["kind"] == "answer"}),
            "capped": sum(1 for r in rs if r["kind"] == "capped"), "errors": sum(1 for r in tool if r.get("is_error")),
            "badjson": sum(1 for r in rs if r["kind"] == "badjson"), "refused_write": sum(1 for r in rs if r["kind"] == "refused-write"),
            "tools": collections.Counter(r["tool"] for r in tool),
            "wall_s": round(rs[-1]["t"] - rs[0]["t"]) if rs else 0}


def cmd_cost():
    print("%-28s %5s %8s %4s %9s %9s %s" % ("cell", "calls", "bytes", "ans", "calls/q", "kB/q", "capped errors badjson wall_s"))
    for c in P.cells():
        s = stats(c[0])
        n = len(truth(c))
        print("%-28s %5d %8d %4d %9.2f %9.2f %d %d %d %d" % (c[0], s["calls"], s["bytes"], s["answers"], s["calls"] / n, s["bytes"] / n / 1000,
                                                             s["capped"], s["errors"], s["badjson"], s["wall_s"]))


def cmd_tools():
    for c in P.cells():
        s = stats(c[0])
        print("%-28s %s%s" % (c[0], dict(s["tools"]), (" refused writes: %d" % s["refused_write"]) if s["refused_write"] else ""))


def cmd_tier():
    hits, total = collections.Counter(), 0
    for c in P.cells():
        for r in calls(c[0]):
            if r["kind"] != "tool" or not r.get("result"):
                continue
            total += 1
            low = r["result"].lower()
            for name, rx in A1.SENTINELS.items():
                if re.search(rx, low):
                    hits[name] += 1
                    print("HIT %s: %s %s %s" % (name, c[0], r["tool"], json.dumps(r["arguments"])[:200]))
    print("tool answers scanned: %d; hits: %s" % (total, dict(hits) or "none"))


def cmd_transcripts(d):
    for line in open(os.path.join(d, "map.tsv")):
        aid, cid, want = line.split()
        p = os.path.join(d, cid + ".jsonl")
        if not os.path.exists(p):
            print("%-28s (no transcript)" % cid)
            continue
        models, tools, cmds, final = collections.Counter(), collections.Counter(), [], ""
        for l in open(p):
            try:
                r = json.loads(l)
            except Exception:
                continue
            m = r.get("message") or {}
            if r.get("type") == "assistant":
                models[m.get("model")] += 1
                for part in m.get("content") or []:
                    if part.get("type") == "tool_use":
                        tools[part["name"]] += 1
                        if part["name"] == "Bash":
                            cmds.append(part["input"].get("command", ""))
                    elif part.get("type") == "text" and part["text"].strip():
                        final = part["text"].strip()
        # A stage counts as the reader's own when it is its kb (by path, ./kb or a shell variable holding the
        # path) or plain shell glue; anything else (python3, grep, head, cat, ...) is listed.
        own = re.compile(r"""^(?:["']?(?:\$\{?K\w*\}?|\$\{?kb\w*\}?|\./kb|%s)["']?(?:\s|$)|\w+=|cd\s|for\s|do\s|done|echo|while\s|if\s|then|fi|else|sleep|true|\(|\)|#)""" % re.escape(os.path.join(RUNS, cid, "kb")), re.I)
        foreign = collections.Counter()
        for c in cmds:
            for stage in re.split(r"\s*(?:\|\||&&|;|\||\n)\s*", c):
                stage = stage.strip()
                if stage and not own.match(stage):
                    foreign[stage.split()[0][:20]] += 1
        foreign = dict(foreign)
        print("%-28s want %-6s got %s; tools %s; stages not its own kb: %d %s\n    FINAL: %s" % (
            cid, want, dict(models), dict(tools), sum(foreign.values()), foreign, " ".join(final.split())[:700]))


def cmd_tables():
    g = json.load(open(os.path.join(HERE, "grades.json")))
    causes = collections.Counter()
    print("| cell | layers (bottom to top) | model | right | of | owners of these layers | fixed reads | calls/q | kB/q | not right |\n|---|---|---|---:|---:|---|---|---:|---:|---|")
    for c in P.cells():
        qs = [q for q, _, _ in truth(c) if q != "B13"]
        gr = g["grades"].get(c[0], {})
        void = "_void" in gr
        bad = {q: v for q, v in gr.items() if not q.startswith("_")}
        for v in bad.values():
            causes[("other model" if c[1] == "3m" else "part 1" if c[1].startswith("1") else "stacks", v["cause"])] += 1
        own = g["owners"].get(c[5], {})
        s = stats(c[0])
        print("| %s | %s | %s | %s | %d | %s | %s | %.1f | %.1f | %s |" % (
            c[0], " + ".join(c[2]), c[4], "void (0)" if void else len(qs) - len(bad), len(qs),
            " / ".join(str(own[l]) for l in c[2]) if own else "", " / ".join(str(g["owners"]["fixed_reads"][l]) for l in c[2]) if c[5] == "quizx" else "",
            s["calls"] / len(truth(c)), s["bytes"] / len(truth(c)) / 1000,
            "; ".join("%s %s" % (q, v["cause"]) for q, v in bad.items())))
    print()
    for k, n in sorted(causes.items()):
        print("%-12s %-12s %d" % (k[0], k[1], n))
    print()
    for label, parts in (("one layer, plain --layer (1b)", ("1b",)), ("same-style stacks (2)", ("2",)), ("mixed stacks (3)", ("3",)), ("mixed, other model (3m)", ("3m",)), ("mixed + kinds hint (5)", ("5",))):
        for qs in ("quiz3", "quizx", "quizb"):
            cs = [c for c in P.cells() if c[1] in parts and c[5] == qs]
            if cs:
                n = len(truth(cs[0]))
                st = [stats(c[0]) for c in cs]
                print("%-32s %-6s cells %d  calls/q %.1f  kB/q %.1f" % (label, qs, len(cs), sum(x["calls"] for x in st) / len(st) / n, sum(x["bytes"] for x in st) / len(st) / n / 1000))


if __name__ == "__main__":
    c = sys.argv[1] if len(sys.argv) > 1 else ""
    if c == "answers":
        cmd_answers(sys.argv[2] if len(sys.argv) > 2 else "")
    elif c == "byq":
        cmd_byq(sys.argv[2], sys.argv[3] if len(sys.argv) > 3 else None)
    elif c == "cost":
        cmd_cost()
    elif c == "tools":
        cmd_tools()
    elif c == "tier":
        cmd_tier()
    elif c == "transcripts":
        cmd_transcripts(sys.argv[2])
    elif c == "tables":
        cmd_tables()
    else:
        print(__doc__)
