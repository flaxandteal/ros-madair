#!/usr/bin/env python3
"""End-to-end effect of storing vectors as int8: re-score the recommended
method with quantised label / definition vectors (query vector stays float32).
Writes results/int8.json."""
import gzip, json, os
import numpy as np
import termlib as T, run as R

def deq(M):
    Q = np.clip(np.rint(M * 127.0), -127, 127).astype(np.int8).astype(np.float32)
    return Q / np.maximum(1e-9, np.linalg.norm(Q, axis=1, keepdims=True))

D = json.load(gzip.open(os.path.join(T.HERE, "results", "concepts.json.gz"), "rt"))
voc = T.Vocab(T.load_concepts())
qs = T.resolve_concept_targets(voc, T.load_queries(os.path.join(T.HERE, "queries", "concepts.psv")))
out = {}
for tag, sup in (("A static", T.Static()), ("B bge", T.Sentence())):
    name = tag + " routed hybrid+alt → def"
    P = D["params"][name]
    row = {}
    for kind in ("float32", "int8"):
        ix = R.Index(voc, sup); ix.set_switches(alt=True)
        if kind == "int8":
            ix.U, ix.DEF = deq(ix.U), deq(ix.DEF)
        res = R.evaluate(ix, R.m_routed, P, qs)
        by = {}
        for r, q in zip(res, qs):
            by.setdefault(R.group_of(q["cls"]), []).append(r["top1"] if R.is_bare(q["cls"]) else r["rank"] == 1)
        row[kind] = {k: round(float(np.mean(v)), 3) for k, v in by.items()}
        row[kind + "_ranks"] = [r["rank"] for r in res]
    row["queries_whose_rank_changed"] = int(sum(a != b for a, b in zip(row.pop("float32_ranks"), row.pop("int8_ranks"))))
    out[name] = row
json.dump(out, open(os.path.join(T.HERE, "results", "int8.json"), "w"), indent=1)
print(json.dumps(out, indent=1))
