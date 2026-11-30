#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Pick the frontier-size parameters (F1 seeds, F2 bboxes) for a multihop corpus.

  python3 -I frontier_seeds.py CORPUS_DIR        # writes CORPUS_DIR/frontier.json

Deterministic, stdlib only, reads only CORPUS_DIR/csv, params.json and READY. frontier.json is
NOT part of the corpus fingerprint (sha256(stats.json || seeds.json)), so adding it leaves
existing results valid; it records the fingerprint it was derived from and consumers must
check it. See SPEC.md "Frontier-size dimension".

F1  one Organisation seed, bucketed by its member count (in-degree on member_of): the size
    of the frontier after the first (reverse) hop. Up to 5 seeds per bucket, the organisations
    whose member count is closest to the target (log distance, ties by id) and within 3x.
F2  concentric square bboxes on the C1 centre, sized to contain ~target Buildings (any role).
    The edge is placed midway between the target-th and the next building (Chebyshev
    distance), so no building sits on a bbox boundary.
"""
import csv, json, math, os, sys

TARGETS = [1, 10, 100, 1000, 10000, 100000]
SEEDS_PER_BUCKET = 5


def main():
    d = sys.argv[1]
    ready = open(os.path.join(d, "READY")).read().strip()
    params = json.load(open(os.path.join(d, "params.json")))

    deg = {}
    with open(os.path.join(d, "csv", "edges__Person__member_of__Organisation.csv"), newline="") as f:
        r = csv.reader(f)
        next(r)
        for _, tgt in r:
            deg[tgt] = deg.get(tgt, 0) + 1
    f1 = []
    for t in TARGETS:
        cand = sorted((abs(math.log(n / t)), o, n) for o, n in deg.items() if t / 3 <= n <= t * 3)
        if not cand:
            continue
        pick = cand[:SEEDS_PER_BUCKET]
        f1.append({"bucket": str(t), "target": t, "seeds": [o for _, o, _ in pick],
                   "first_hop": [n for _, _, n in pick]})

    b = params["C1"]["bbox"]
    cx, cy = (b["min_lng"] + b["max_lng"]) / 2, (b["min_lat"] + b["max_lat"]) / 2
    dist = []
    with open(os.path.join(d, "csv", "nodes_Building.csv"), newline="") as f:
        r = csv.DictReader(f)
        for row in r:
            dist.append(max(abs(float(row["lng"]) - cx), abs(float(row["lat"]) - cy)))
    dist.sort()
    f2 = []
    for t in TARGETS:
        if t < 10 or t > len(dist) // 2:
            continue
        k = t  # first index whose distance is strictly greater than dist[t-1]
        while k < len(dist) and dist[k] == dist[t - 1]:
            k += 1
        if k >= len(dist):
            continue
        h = (dist[k - 1] + dist[k]) / 2
        f2.append({"bucket": str(t), "target": t, "buildings": k,
                   "bbox": {"min_lng": cx - h, "min_lat": cy - h, "max_lng": cx + h, "max_lat": cy + h}})

    out = {"corpus_fingerprint": ready, "F1": {"buckets": f1},
           "F2": {"centre": {"lng": cx, "lat": cy}, "buckets": f2}}
    p = os.path.join(d, "frontier.json")
    with open(p, "w") as f:
        json.dump(out, f, indent=1, sort_keys=True)
        f.write("\n")
    for x in f1:
        print("F1", x["bucket"], x["first_hop"])
    for x in f2:
        print("F2", x["bucket"], x["buildings"])
    print("wrote", p)


if __name__ == "__main__":
    main()
