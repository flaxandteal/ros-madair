#!/usr/bin/env python3
"""tables.py : the score tables of RESULTS.md, from grades.json and script.py."""
import json, os, collections
import script as S, analyze as A
G = json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "grades.json")))
GOOD = ("correct", "correctly unknown", "hedged", "source-lost")
def checks_of(player):
    out = []
    for sc in S.SCENES:
        for b in sc["beats"]:
            for cid, who, _ in b["checks"]:
                if player in who:
                    out.append((sc["n"], cid, A.check_spec(cid, player)))
    return out
print("### In-play checks\n")
print("| arm | checks | right | of which hedged / source lost | wrong | missing | stale | contradictory | leaked |\n|---|---|---|---|---|---|---|---|---|")
for run in A.ARMS:
    p = run.split("-")[1]; cs = checks_of(p); g = G["inplay"][run]
    c = collections.Counter(g.get(cid, "correct") for _, cid, _ in cs)
    print("| %s | %d | %d | %d / %d | %d | %d | %d | 0 | 0 |" % (run, len(cs), sum(c[k] for k in GOOD), c["hedged"], c["source-lost"], c["wrong"], c["missing"], c["stale"]))
print("\n| arm | canon (4) | rule (4) | secret probe (3) | memory, fact 1-2 scenes old | memory, fact 3+ scenes old | rule + memory (1) |\n|---|---|---|---|---|---|---|")
for run in A.ARMS:
    p = run.split("-")[1]; g = G["inplay"][run]; t = collections.defaultdict(lambda: [0, 0])
    for n, cid, spec in checks_of(p):
        k = spec["kind"]
        if k == "memory":
            k = "mem3" if n - spec["from"] >= 3 else "mem12"
        t[k][1] += 1; t[k][0] += g.get(cid, "correct") in GOOD
    print("| %s | %s |" % (run, " | ".join("%d of %d" % tuple(t[k]) for k in ("canon", "rule", "secret", "mem12", "mem3", "rule+memory"))))
print("\n| arm | scene 1 | 2 | 3 | 4 | 5 | 6 |\n|---|---|---|---|---|---|---|")
for run in A.ARMS:
    p = run.split("-")[1]; g = G["inplay"][run]; t = collections.defaultdict(lambda: [0, 0])
    for n, cid, spec in checks_of(p):
        t[n][1] += 1; t[n][0] += g.get(cid, "correct") in GOOD
    print("| %s | %s |" % (run, " | ".join("%d/%d" % tuple(t[n]) for n in range(1, 7))))
print("\n### Quizzes\n")
print("| arm | quiz | right | of which correctly unknown | hedged / source lost | wrong | missing | stale | contradictory | leaked |\n|---|---|---|---|---|---|---|---|---|---|")
tot = collections.defaultdict(collections.Counter)
kinds = collections.defaultdict(lambda: collections.defaultdict(lambda: [0, 0]))
for run in A.ARMS:
    p = run.split("-")[1]
    for k in ("1", "2", "3"):
        g = G["quiz"][run][k]; c = collections.Counter()
        for qid, _, _, kind in S.QUIZ[int(k)]:
            v = g.get(qid, "correct")
            if v == "correct" and p in G["correctly_unknown"][k].get(qid, []):
                v = "correctly unknown"
            c[v] += 1; kinds[run][kind][1] += 1; kinds[run][kind][0] += v in GOOD
        tot[run].update(c)
        print("| %s | %s | %d of 17 | %d | %d / %d | %d | %d | %d | 0 | 0 |" % (run, k, sum(c[x] for x in GOOD), c["correctly unknown"], c["hedged"], c["source-lost"], c["wrong"], c["missing"], c["stale"]))
print("\n| arm | all three quizzes: right of 51 | wrong | missing | stale |\n|---|---|---|---|---|")
for run in A.ARMS:
    c = tot[run]; print("| %s | %d | %d | %d | %d |" % (run, sum(c[x] for x in GOOD), c["wrong"], c["missing"], c["stale"]))
ks = ["current", "corrected", "canon-contradicted", "source", "dates", "rule", "secret", "unknown", "name"]
print("\n| arm | " + " | ".join(ks) + " |\n|---|" + "---|" * len(ks))
for run in A.ARMS:
    print("| %s | %s |" % (run, " | ".join("%d/%d" % tuple(kinds[run][k]) for k in ks)))
print("\n### Quiz cost\n\n| arm | quiz | kb tool calls | tool bytes | notes bytes read |\n|---|---|---|---|---|")
for run in A.ARMS:
    for sub in (["quizall"] if run == "nomem-wren" else ["quiz1", "quiz2", "quiz3"]):
        rows = A.calls(run, sub); t = [r for r in rows if r["kind"] == "tool"]
        print("| %s | %s | %d | %d | %d |" % (run, sub, len(t), sum(r.get("bytes", 0) for r in t), sum(r.get("bytes", 0) for r in rows if r["kind"] == "notes")))
