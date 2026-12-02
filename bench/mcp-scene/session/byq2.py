#!/usr/bin/env python3
"""byq2.py acts N | quiz K : the second run's answers side by side per check / question (for hand grading)."""
import sys
import analyze2 as A, script as S
def acts(n, width=230):
    for sc in S.SCENES:
        if sc["n"] != n: continue
        for b in sc["beats"]:
            for cid, who, text in b["checks"]:
                print("\n%s [%s] TRUTH: %s" % (cid, S.CHECKS[cid]["kind"], S.CHECKS[cid]["truth"]))
                for run in A.RUNS2:
                    if run.split("-")[1] not in who: continue
                    rows = [r for r in A.calls(run) if r["phase"] == "scene%d" % n and r["kind"] == "act" and r["check"] == cid]
                    print("  %-13s %s" % (run, rows[-1]["text"][:width] if rows else "(none)"))
def quiz(k, width=270):
    for qid, text, truth, kind in S.QUIZ[k]:
        print("\n%s [%s] TRUTH: %s" % (qid, kind, str(truth)[:260]))
        for run in A.RUNS2:
            rows = [r for r in A.calls(run, "quiz%d" % k) if r["kind"] == "answer" and r["q"] == qid]
            print("  %-13s %s" % (run, rows[-1]["text"][:width] if rows else "(none)"))
if __name__ == "__main__":
    (acts if sys.argv[1] == "acts" else quiz)(int(sys.argv[2]))
