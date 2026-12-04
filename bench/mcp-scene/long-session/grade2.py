#!/usr/bin/env python3
"""Grading of the second long-session run (arms B and C), with a sample of the first run's B and C
answers mixed into the same blind sheet so that old and new grades can be compared.

  grade2.py sheet            long-session-2/grading/: sheet.json (shuffled, no run, arm or run-set on it),
                             sheet-part1..3.json, key.json, firstpass.json
  grade2.py merge FILE...    graders' {id: grade} files -> grader.json; lists what is to be read
  grade2.py final [FILE]     FILE = {id: grade} after adjudication -> grades-2.json beside this file
  grade2.py scores           the tables, first run (grades3.json) and second run (grades-2.json) side by side

The first-run sample: for every question and check, one first-run B or C answer drawn at random,
and besides those every first-run B or C answer whose final grade was not `correct`.
"""
import sys, os, json, random, statistics
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
os.environ.setdefault("RM_LONG_OUT", "long-session-2")
import script3 as X
import harness3 as H
import analyze3 as A

RUNS = ["b1", "b2", "b3", "c1", "c2", "c3"]
OLD = os.path.join(H.DATA, "long-session")
G = os.path.join(H.OUT, "grading")
RIGHT, NOT_RIGHT = A.RIGHT, A.NOT_RIGHT


def answers_in(base):
    out = []
    for run in RUNS:
        acts, qs = {}, {}
        for name, into, kind, key in (("calls.jsonl", acts, "act", "check"), (os.path.join("quiz", "calls.jsonl"), qs, "answer", "q")):
            p = os.path.join(base, "runs", run, name)
            for l in (open(p) if os.path.exists(p) else []):
                c = json.loads(l)
                if c["kind"] == kind:
                    into[c[key].upper().rstrip(".:") if kind == "answer" else c[key]] = c["text"]
        for cid in A.check_ids():
            out.append((run, "check", cid, acts.get(cid)))
        for q in X.FINAL:
            out.append((run, "quiz", q[0], qs.get(q[0])))
    return out


def old_grade(g3, run, kind, q):
    return g3["quiz" if kind == "quiz" else "inplay"][run].get(q, "correct")


def cmd_sheet():
    os.makedirs(G, exist_ok=True)
    rnd = random.Random(20261204)
    g3 = json.load(open(os.path.join(HERE, "grades3.json")))
    items = [("new",) + a for a in answers_in(H.OUT)]
    old = answers_in(OLD)
    byq = {}
    for a in old:
        byq.setdefault(a[2], []).append(a)
    picked = set()
    for q in sorted(byq):
        a = rnd.choice(byq[q])
        picked.add(a[:3])
        items.append(("old-random",) + a)
    for a in old:
        if a[:3] not in picked and old_grade(g3, a[0], a[1], a[2]) != "correct":
            items.append(("old-notcorrect",) + a)
    rows, key, fp = [], {}, {}
    for st, run, kind, qid, text in items:
        i = "%06x" % rnd.getrandbits(24)
        while i in key:
            i = "%06x" % rnd.getrandbits(24)
        key[i] = {"set": st, "run": run, "kind": kind, "q": qid}
        if st != "new":
            key[i]["first_run_grade"] = old_grade(g3, run, kind, qid)
        fp[i] = A.first_pass(kind, qid, text)
        if kind == "quiz":
            q = [q for q in X.FINAL if q[0] == qid][0]
            question, truth, typ = q[3], q[4], X.TYPES[q[1]]
        else:
            question, truth, typ = A.check_text(qid), A.spec(qid)["truth"], "in play, " + A.spec(qid)["kind"]
        rows.append({"id": i, "q": qid, "type": typ, "question": question, "expected": truth, "answer": text})
    rows.sort(key=lambda r: (r["q"], r["id"]))
    json.dump(rows, open(os.path.join(G, "sheet.json"), "w"), ensure_ascii=False, indent=1)
    json.dump(key, open(os.path.join(G, "key.json"), "w"), indent=1)
    json.dump(fp, open(os.path.join(G, "firstpass.json"), "w"), indent=1)
    n, qids = 3, sorted({r["q"] for r in rows})
    for p in range(n):
        part = [r for r in rows if qids.index(r["q"]) % n == p]
        json.dump(part, open(os.path.join(G, "sheet-part%d.json" % (p + 1)), "w"), ensure_ascii=False, indent=1)
        print("part", p + 1, len(part))
    import collections
    print(len(rows), "answers;", dict(collections.Counter(k["set"] for k in key.values())), sum(1 for r in rows if r["answer"] is None), "not given")


def cmd_merge(files):
    fp = json.load(open(os.path.join(G, "firstpass.json")))
    rows = {r["id"]: r for r in json.load(open(os.path.join(G, "sheet.json")))}
    graded = {}
    for f in files:
        graded.update(json.load(open(f)))
    todo = []
    for i, r in rows.items():
        m = graded.get(i)
        if m is None:
            todo.append((i, "UNGRADED", fp[i]))
        elif (m in RIGHT) != (fp[i] in RIGHT) or m not in RIGHT:
            todo.append((i, m, fp[i]))
    json.dump(graded, open(os.path.join(G, "grader.json"), "w"), indent=1)
    print(len(graded), "graded;", len(todo), "to read (not right, or grader and first pass disagree)")
    for i, m, f in sorted(todo, key=lambda t: rows[t[0]]["q"]):
        r = rows[i]
        print("\n%s  %s  grader=%s  regex=%s\n  EXPECTED: %s\n  ANSWER:   %s" % (i, r["q"], m, f, r["expected"], r["answer"]))


def cmd_final(path=None):
    key = json.load(open(os.path.join(G, "key.json")))
    grades = json.load(open(os.path.join(G, "grader.json")))
    changed = json.load(open(path)) if path else {}
    grades.update(changed)
    fp = json.load(open(os.path.join(G, "firstpass.json")))
    out = {"_comment": "Long session, second run (arms B and C on the corrected `remember`), per-answer grades. Everything not "
                       "listed under a run is `correct`. right = correct, hedged, source-lost; not right = wrong, missing, stale, "
                       "partial. `quiz`: the 31 final questions; `inplay`: the 45 checks. Graded blind to run and to which run-set "
                       "an answer came from (RESULTS-2.md). `first_run_regraded`: the first run's B and C answers that were mixed "
                       "into the same sheet, with the grade they got then and now.",
           "quiz": {r: {} for r in RUNS}, "inplay": {r: {} for r in RUNS}, "regex_first_pass_disagreed": 0,
           "adjudicated": len(changed), "first_run_regraded": []}
    for i, k in sorted(key.items()):
        gr = grades[i]
        assert gr in RIGHT + NOT_RIGHT, (i, gr)
        if k["set"] == "new":
            if (gr in RIGHT) != (fp[i] in RIGHT):
                out["regex_first_pass_disagreed"] += 1
            if gr != "correct":
                out["quiz" if k["kind"] == "quiz" else "inplay"][k["run"]][k["q"]] = gr
        else:
            out["first_run_regraded"].append({"set": k["set"], "run": k["run"], "q": k["q"], "then": k["first_run_grade"], "now": gr})
    json.dump(out, open(os.path.join(HERE, "grades-2.json"), "w"), indent=1)
    rr = out["first_run_regraded"]
    for st in ("old-random", "old-notcorrect"):
        s = [x for x in rr if x["set"] == st]
        same = sum(1 for x in s if x["then"] == x["now"])
        side = sum(1 for x in s if (x["then"] in RIGHT) == (x["now"] in RIGHT))
        print("%s: %d answers; same grade %d; same side (right / not right) %d" % (st, len(s), same, side))
        for x in s:
            if (x["then"] in RIGHT) != (x["now"] in RIGHT):
                print("   changed side:", x)
    print("grades-2.json written")


def rng(v):
    return "%s (%s)" % (" / ".join(str(x) for x in v), ("%.1f" % statistics.mean(v)).rstrip("0").rstrip("."))


def cmd_scores():
    g1 = json.load(open(os.path.join(HERE, "grades3.json")))
    g2 = json.load(open(os.path.join(HERE, "grades-2.json")))
    ids = A.check_ids()
    mem = [c for c in ids if A.spec(c)["kind"] in A.GRADED_KINDS]
    late = [c for c in mem if int(c[1]) >= 7]
    first = [c for c in mem if c.split(".")[1].startswith("1") and int(c[1]) >= 2]
    rows = [("A notes, first run (not re-run)", g1, "a"), ("B first run", g1, "b"), ("B second run", g2, "b"), ("C first run", g1, "c"), ("C second run", g2, "c")]
    print("| arm, run | all 31 | " + " | ".join("%s (%d)" % (X.TYPES[t], sum(1 for q in X.FINAL if q[1] == t)) for t in X.TYPES) + " | stale answers |\n|---|---|" + "---|" * (len(X.TYPES) + 1))
    for label, g, a in rows:
        rs = [a + str(i) for i in (1, 2, 3)]
        cells = [rng([sum(1 for q in X.FINAL if g["quiz"][r].get(q[0], "correct") in RIGHT) for r in rs])]
        for t in X.TYPES:
            cells.append(" / ".join(str(sum(1 for q in X.FINAL if q[1] == t and g["quiz"][r].get(q[0], "correct") in RIGHT)) for r in rs))
        cells.append(" / ".join(str(sum(1 for q in X.FINAL if g["quiz"][r].get(q[0]) == "stale")) for r in rs))
        print("| %s | %s |" % (label, " | ".join(cells)))
    print("\n| arm, run | all %d | the %d that need memory | of those, scenes 7 to 9 (%d) | first beat of scenes 2 to 9 (%d) | stale |\n|---|---|---|---|---|---|" % (len(ids), len(mem), len(late), len(first)))
    for label, g, a in rows:
        rs = [a + str(i) for i in (1, 2, 3)]
        f = lambda sel: [sum(1 for c in sel if g["inplay"][r].get(c, "correct") in RIGHT) for r in rs]
        print("| %s | %s | %s | %s | %s | %s |" % (label, rng(f(ids)), " / ".join(map(str, f(mem))), " / ".join(map(str, f(late))), " / ".join(map(str, f(first))),
                                                " / ".join(str(sum(1 for c in ids if g["inplay"][r].get(c) == "stale")) for r in rs)))
    print("\nSecond run, every answer not right:")
    for r in RUNS:
        for part in ("quiz", "inplay"):
            for q, gr in sorted(g2[part][r].items()):
                if gr not in RIGHT:
                    print("  %s %s %s: %s" % (r, part, q, gr))
    print("\nSecond run, right with a mark (hedged / source-lost):", sum(1 for r in RUNS for part in ("quiz", "inplay") for gr in g2[part][r].values() if gr in ("hedged", "source-lost")))


if __name__ == "__main__":
    c = sys.argv[1] if len(sys.argv) > 1 else ""
    if c == "sheet":
        cmd_sheet()
    elif c == "merge":
        cmd_merge(sys.argv[2:])
    elif c == "final":
        cmd_final(sys.argv[2] if len(sys.argv) > 2 else None)
    elif c == "scores":
        cmd_scores()
    else:
        print(__doc__)
