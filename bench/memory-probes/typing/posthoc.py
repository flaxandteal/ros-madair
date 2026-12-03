#!/usr/bin/env python3
"""Two counts added AFTER the results were seen (not in PROTOCOL.md).

1. How many distinct (subject class, property) queries the 29 per-fact queries
   of the practical test come to, per condition: a query shared by several
   facts cannot tell them apart.
2. Statements whose object `literal` holds a value instead of a kind (a schema
   defect by the participant; such an object agrees with nothing).

Usage: python3 posthoc.py [RUN_DIR]   (reads RUN_DIR/../results.json)
"""
import json, os, sys
from collections import Counter
import analyze as A

res = json.load(open(os.path.join(A.RUN, "..", "results.json")))
print("| cond | distinct queries over 29 facts | facts whose query is theirs alone | most shared query (facts) |\n|---|---|---|---|")
for c in ("1", "2", "3"):
    q = Counter(" ".join(f["query"]["sp"]) for f in res["conditions"][c]["facts"].values())
    top, n = q.most_common(1)[0]
    print(f"| {c} | {len(q)} | {sum(1 for v in q.values() if v == 1)} | `{top}` ({n}) |")
print()
print("| participant | statements with a value in `literal` |\n|---|---|")
for p in A.PARTS:
    ans, _ = A.load(p)
    n = sum(1 for sts in ans.values() for s in sts if "bad_literal_kind" in s["flags"])
    if n:
        print(f"| {p['pid']} | {n} |")
