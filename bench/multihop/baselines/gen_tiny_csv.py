#!/usr/bin/env python3
"""Tiny synthetic corpus in exactly the SPEC baseline CSV format, for validating the
WP0.4 loaders/queries/runner before the real corpus exists.

  python3 -I gen_tiny_csv.py OUT_DIR [--scale N]

Writes OUT_DIR/csv/nodes_<Model>.csv, OUT_DIR/csv/edges__<Src>__<pred>__<Tgt>.csv,
OUT_DIR/seeds.json, OUT_DIR/params.json (C1 bbox) and OUT_DIR/stats.json (WP0.1 format). Deterministic (RNG 42).
Not the WP0.1 generator: degrees/geo only roughly follow SPEC (skewed, clustered).
"""
import csv, json, os, random, sys, uuid

NS = uuid.UUID("6f1c6a52-6b2d-4c1e-9a43-000000000004")
ROLES = ["Shelter", "Hospital", "School", "Depot", "Housing"]
CENTRES = [(-6.26, 53.35), (-5.93, 54.60), (-8.47, 51.90), (-9.05, 53.27)]


def uid(model, i):
    return str(uuid.uuid5(NS, f"{model}/{i}"))


def zipf_pick(rng, n, s=1.2):
    # cheap power-law index in [0, n): hubs at low indices
    while True:
        k = int(rng.paretovariate(s)) - 1
        if k < n:
            return k


def main():
    out = sys.argv[1]
    scale = int(sys.argv[sys.argv.index("--scale") + 1]) if "--scale" in sys.argv else 500
    rng = random.Random(42)
    n = {"Building": scale, "Person": scale, "Organisation": scale // 10,
         "Policy": scale // 4, "Lemma": scale, "Sense": 2 * scale, "Example": 2 * scale}
    ids = {m: [uid(m, i) for i in range(k)] for m, k in n.items()}
    csvdir = os.path.join(out, "csv")
    os.makedirs(csvdir, exist_ok=True)

    # nodes
    blds = []
    for i, b in enumerate(ids["Building"]):
        cx, cy = CENTRES[zipf_pick(rng, len(CENTRES))]
        blds.append((b, f"Building {i}", rng.choice(ROLES),
                     round(cx + rng.gauss(0, 0.03), 6), round(cy + rng.gauss(0, 0.03), 6)))
    with open(os.path.join(csvdir, "nodes_Building.csv"), "w", newline="") as f:
        w = csv.writer(f, lineterminator="\n"); w.writerow(["id", "name", "role", "lng", "lat"]); w.writerows(blds)
    for m in n:
        if m == "Building":
            continue
        with open(os.path.join(csvdir, f"nodes_{m}.csv"), "w", newline="") as f:
            w = csv.writer(f, lineterminator="\n"); w.writerow(["id", "name"])
            w.writerows((x, f"{m} {i}") for i, x in enumerate(ids[m]))

    E = {}

    def add(src, pred, tgt, s, t):
        E.setdefault((src, pred, tgt), set()).add((s, t))

    def fan(src, pred, tgt, lo, hi, zipf=False, exclude_self=False):
        for s in ids[src]:
            for _ in range(rng.randint(lo, hi)):
                j = zipf_pick(rng, n[tgt]) if zipf else rng.randrange(n[tgt])
                t = ids[tgt][j]
                if exclude_self and t == s:
                    continue
                add(src, pred, tgt, s, t)

    fan("Building", "keyholder", "Person", 0, 3)
    fan("Building", "insured_by", "Policy", 0, 1)
    fan("Person", "member_of", "Organisation", 0, 2, zipf=True)
    fan("Person", "carer", "Person", 0, 1, exclude_self=True)
    fan("Person", "lives_at", "Building", 0, 1)
    fan("Organisation", "holds_keys_for", "Building", 1, 9, zipf=True)
    fan("Policy", "covers", "Building", 1, 7, zipf=True)
    for p in ids["Policy"]:
        add("Policy", "insurer", "Organisation", p, ids["Organisation"][zipf_pick(rng, n["Organisation"])])
    # parent forest: org i -> some org j < i, depth bounded by 8
    depth = {}
    for i, o in enumerate(ids["Organisation"]):
        depth[i] = 0
        if i > 0 and rng.random() < 0.8:
            j = rng.randrange(max(0, i - 20), i)
            if depth[j] < 8:
                add("Organisation", "parent", "Organisation", o, ids["Organisation"][j])
                depth[i] = depth[j] + 1
    fan("Lemma", "sense", "Sense", 1, 4)
    fan("Lemma", "see_also", "Lemma", 0, 4, zipf=True, exclude_self=True)
    # derived_from chains <= 10: lemma i -> lemma i-1 within blocks of 11
    for i, l in enumerate(ids["Lemma"]):
        if i % 11 != 0 and rng.random() < 0.85:
            add("Lemma", "derived_from", "Lemma", l, ids["Lemma"][i - 1])
    fan("Sense", "gloss", "Sense", 0, 2, exclude_self=True)
    fan("Sense", "example", "Example", 0, 3)
    for e in ids["Example"]:
        add("Example", "contributor", "Person", e, ids["Person"][zipf_pick(rng, n["Person"])])

    for (s, p, t), rows in sorted(E.items()):
        with open(os.path.join(csvdir, f"edges__{s}__{p}__{t}.csv"), "w", newline="") as f:
            w = csv.writer(f, lineterminator="\n"); w.writerow(["src", "tgt"]); w.writerows(sorted(rows))

    def having_out(key):
        return sorted({s for s, _ in E[key]})

    def having_in(key):
        return sorted({t for _, t in E[key]})

    pools = {
        "Q1": having_out(("Lemma", "see_also", "Lemma")),
        "Q2": having_out(("Lemma", "derived_from", "Lemma")),
        "Q3": having_out(("Lemma", "sense", "Sense")),
        "Q4": having_out(("Building", "keyholder", "Person")),
        "Q5": having_out(("Organisation", "parent", "Organisation")),
        "Q6": having_out(("Building", "insured_by", "Policy")),
        "Q7": having_in(("Person", "lives_at", "Building")),
        "C2": sorted(set().union(*(having_in(k) for k in E if k[2] == "Building"))),
    }
    srng = random.Random(42)
    seeds = {q: srng.sample(p, 20) for q, p in pools.items()}
    with open(os.path.join(out, "seeds.json"), "w") as f:
        json.dump(seeds, f, indent=1)
    cx, cy = CENTRES[0]
    with open(os.path.join(out, "params.json"), "w") as f:
        json.dump({"C1_bbox": [cx - 0.05, cy - 0.05, cx + 0.05, cy + 0.05]}, f)
    stats = {"edges": {f"edges__{s}__{p}__{t}": len(v) for (s, p, t), v in sorted(E.items())},
             "edges_total": sum(len(v) for v in E.values()), "resources": dict(sorted(n.items())),
             "resources_total": sum(n.values())}
    with open(os.path.join(out, "stats.json"), "w") as f:
        json.dump(stats, f, indent=1)
    print(f"{sum(n.values())} nodes, {sum(len(v) for v in E.values())} edges -> {out}")


if __name__ == "__main__":
    main()
