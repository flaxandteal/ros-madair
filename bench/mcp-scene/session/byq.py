#!/usr/bin/env python3
"""byq.py acts N | quiz K : answers side by side per check / question (for hand grading)."""
import sys, json
import analyze as A, script as S
def acts(n):
    for sc in S.SCENES:
        if sc["n"] != n: continue
        for b in sc["beats"]:
            for cid, who, text in b["checks"]:
                print("\n%s [%s] TRUTH: %s" % (cid, S.CHECKS[cid]["kind"], S.CHECKS[cid]["truth"]))
                for run in A.ARMS:
                    if run.split("-")[1] not in who: continue
                    rows = [r for r in A.calls(run) if r["phase"] == "scene%d" % n]
                    pend, got = 0, None
                    for r in rows:
                        if r["kind"] in ("tool", "notes"): pend += 1
                        elif r["kind"] == "next": pend = 0
                        elif r["kind"] == "act":
                            if r["check"] == cid: got = (pend, r["text"])
                            pend = 0
                    print("  %s (%s lookups): %s" % (run[:9], got[0] if got else "-", got[1] if got else "(none)"))
def quiz(k):
    for qid, text, truth, kind in S.QUIZ[k]:
        print("\n%s [%s] TRUTH: %s" % (qid, kind, truth))
        for run in A.ARMS:
            if run == "nomem-wren":
                rows = [r for r in A.calls(run, "quizall") if r["kind"] == "answer" and r["q"] == "K%d%s" % (k, qid)]
            else:
                rows = [r for r in A.calls(run, "quiz%d" % k) if r["kind"] == "answer" and r["q"] == qid]
            print("  %s: %s" % (run[:9], rows[-1]["text"] if rows else "(none)"))
if __name__ == "__main__":
    (acts if sys.argv[1] == "acts" else quiz)(int(sys.argv[2]))
