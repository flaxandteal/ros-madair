#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Generate a text-heavy emit input for the native text index benchmark.

The multihop corpus (bench/multihop) has no real text: every name is a model
word plus a unique number ("Person 123", "lemma20000"). This writes ONE model
("Doc") whose text has a natural-language SHAPE instead: a Zipf-distributed
vocabulary, a short title and a longer body per resource, plus a `kind` concept
for a structured filter.

    gen_text_corpus.py <out_dir> [--docs 250000] [--vocab 100000] [--seed 42]

Deterministic for a given seed. Output: <out_dir>/graphs/doc.json and
<out_dir>/resources/doc/doc_NNNNN.json (20k resources per file), and
<out_dir>/text-params.json with probe terms of known document frequency.
"""
import argparse
import bisect
import itertools
import json
import os
import random

GRAPH = "9d000000-0000-4000-8000-000000000000"
ROOT = "9d000000-0000-4000-8000-000000000001"
NG_TITLE, N_TITLE = "9d000001-0000-4000-8000-00000000000a", "9d000001-0000-4000-8000-00000000000b"
NG_BODY, N_BODY = "9d000002-0000-4000-8000-00000000000a", "9d000002-0000-4000-8000-00000000000b"
NG_KIND, N_KIND = "9d000003-0000-4000-8000-00000000000a", "9d000003-0000-4000-8000-00000000000b"
KINDS = ["report", "survey", "letter", "minute", "notice"]

SYLLABLES = ["ba", "ce", "di", "fo", "gu", "ha", "le", "mi", "no", "pu", "ra", "se", "ti",
             "vo", "zu", "ách", "éir", "ín", "óg", "úil", "bh", "ch", "mh", "th", "an", "or"]


def vocabulary(n, rng):
    """n distinct pseudo-words; frequent ranks get short words, like real text."""
    words, seen = [], set()
    while len(words) < n:
        k = 1 + min(4, int(len(words) ** 0.25 / 2)) + rng.randint(0, 1)
        w = "".join(rng.choice(SYLLABLES) for _ in range(k))
        if w not in seen:
            seen.add(w)
            words.append(w)
    return words


def node(nid, ng, alias, dt):
    return {"nodeid": nid, "nodegroup_id": ng, "name": alias, "alias": alias, "datatype": dt,
            "graph_id": GRAPH, "istopnode": False, "is_collector": True, "isrequired": False,
            "issearchable": True, "exportable": False, "sortorder": 0}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--docs", type=int, default=250_000)
    ap.add_argument("--vocab", type=int, default=100_000)
    ap.add_argument("--seed", type=int, default=42)
    a = ap.parse_args()
    rng = random.Random(a.seed)
    vocab = vocabulary(a.vocab, rng)
    # Zipf(s = 1.07) cumulative weights over the vocabulary ranks.
    cum = list(itertools.accumulate(1.0 / (r ** 1.07) for r in range(1, a.vocab + 1)))
    total = cum[-1]

    def draw(k):
        return [vocab[bisect.bisect_left(cum, rng.random() * total)] for _ in range(k)]

    os.makedirs(os.path.join(a.out, "graphs"), exist_ok=True)
    rdir = os.path.join(a.out, "resources", "doc")
    os.makedirs(rdir, exist_ok=True)
    root = {"nodeid": ROOT, "name": "Doc", "alias": "doc", "datatype": "semantic",
            "graph_id": GRAPH, "istopnode": True}
    graph = {"graph": [{
        "graphid": GRAPH, "name": "Doc", "root": root,
        "nodes": [root, node(N_TITLE, NG_TITLE, "title", "string"),
                  node(N_BODY, NG_BODY, "body", "string"), node(N_KIND, NG_KIND, "kind", "concept")],
        "nodegroups": [{"nodegroupid": ng, "cardinality": "1", "parentnodegroup_id": None}
                       for ng in (NG_TITLE, NG_BODY, NG_KIND)],
        "edges": [{"edgeid": f"e{i}", "domainnode_id": ROOT, "rangenode_id": n, "graph_id": GRAPH}
                  for i, n in enumerate((N_TITLE, N_BODY, N_KIND))],
    }]}
    with open(os.path.join(a.out, "graphs", "doc.json"), "w") as f:
        json.dump(graph, f)

    df = {}
    per_file = 20_000
    for start in range(0, a.docs, per_file):
        rows = []
        for i in range(start, min(a.docs, start + per_file)):
            rid = f"9d100000-0000-4000-8000-{i:012x}"
            title = draw(rng.randint(2, 6))
            body = draw(max(5, int(rng.lognormvariate(3.5, 0.6))))
            for w in set(title) | set(body):
                df[w] = df.get(w, 0) + 1
            name = " ".join(title).capitalize()

            def tile(k, ng, n, v):
                return {"tileid": f"9d2{k}0000-0000-4000-8000-{i:012x}", "nodegroup_id": ng,
                        "parenttile_id": None, "resourceinstance_id": rid, "sortorder": 0,
                        "provisionaledits": None, "data": {n: v}}
            rows.append({
                "resourceinstance": {"resourceinstanceid": rid, "graph_id": GRAPH, "name": name,
                                     "legacyid": None,
                                     "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
                "tiles": [tile(0, NG_TITLE, N_TITLE, {"en": {"value": name, "direction": "ltr"}}),
                          tile(1, NG_BODY, N_BODY, {"en": {"value": " ".join(body), "direction": "ltr"}}),
                          tile(2, NG_KIND, N_KIND, KINDS[i % len(KINDS)])]})
        with open(os.path.join(rdir, f"doc_{start // per_file:05d}.json"), "w") as f:
            json.dump({"business_data": {"resources": rows}}, f, ensure_ascii=False)

    # Probe terms of known document frequency (as generated, before folding —
    # two words that fold together would add up; the bench reports actual rows).
    ranked = sorted(df.items(), key=lambda kv: (-kv[1], kv[0]))
    pick = lambda target: min(ranked, key=lambda kv: (abs(kv[1] - target), kv[0]))
    params = {"docs": a.docs, "vocab": a.vocab, "seed": a.seed, "graph_id": GRAPH,
              "distinct_words_used": len(df),
              "top": ranked[:3],
              "common": pick(a.docs // 4), "medium": pick(a.docs // 100),
              "rare": pick(3), "kinds": KINDS}
    with open(os.path.join(a.out, "text-params.json"), "w") as f:
        json.dump(params, f, ensure_ascii=False, indent=1)
    print(json.dumps(params, ensure_ascii=False))


if __name__ == "__main__":
    main()
