#!/usr/bin/env python3
"""Spike: can the words of the RECORDS filed under a concept stand in for
synonyms nobody maintains?  (bonn's "distinctive words from filed records".)

For every concept field of every head given, each concept gets the terms that
are distinctive in the name + description of the records tagged with it,
relative to the other records that have the field.  Evaluated by 5-fold
cross-validation: can a held-out record's text be assigned to its concept?

  record_words.py <head_dir>... [--json out.json] [--top 8] [--guess FIELD=text ...]

Reads the head's Parquet directly (resources_*, concepts_*, graph*.json); it
needs no reader and does not care about the head's format version.
"""
import sys, os, glob, json, math, re, random, unicodedata, collections
import duckdb

STOP = set("a an the of and or for to in on at by with from as is are was be this that its it "
           "into over off per via no not".split())

def toks(s):
    s = unicodedata.normalize("NFKD", s or "")
    s = "".join(ch for ch in s if not unicodedata.combining(ch)).lower()
    return [t for t in re.split(r"[^0-9a-z]+", s) if len(t) > 1 and not t.isdigit() and t not in STOP]

def load(head):
    con = duckdb.connect()
    res = glob.glob(os.path.join(head, "resources_*.parquet"))
    con_files = glob.glob(os.path.join(head, "concepts_*.parquet"))
    if not res or not con_files:
        return None
    text = {r: toks((n or "") + " " + (d or "")) for r, n, d in con.execute(
        f"select resource_id, descriptor, descriptor_description from read_parquet({res!r}, union_by_name=true)").fetchall()}
    labels = {}
    cat = os.path.join(head, "concept_catalog.parquet")
    if os.path.exists(cat):
        labels = dict(con.execute(f"select concept_id, label from '{cat}'").fetchall())
    alias = {}
    for g in glob.glob(os.path.join(head, "graph*.json")):
        try:
            d = json.load(open(g))
        except Exception:
            continue
        for gr in (d.get("graph", [d]) if isinstance(d, dict) else d):
            for n in (gr.get("nodes") or []) if isinstance(gr, dict) else []:
                alias[n["nodeid"]] = n.get("alias") or n.get("name") or n["nodeid"]
    fields = collections.defaultdict(lambda: collections.defaultdict(set))  # node -> rid -> {concept}
    for rid, node, cid in con.execute(
            f"select distinct resource_id, node_id, concept_id from read_parquet({con_files!r}, union_by_name=true)").fetchall():
        if rid in text:
            fields[node][rid].add(labels.get(cid, cid))
    return text, fields, alias

MIN_SUPPORT = 2   # records of the concept a term must occur in
MIN_G2 = 0.0      # log-likelihood ratio (G-test) the association must reach; 10.83 ~ p < 0.001

def g2(a, n1, b, n2):
    """G-test for term presence in (a of n1) concept records vs (b of n2) others."""
    def ll(k, n, p):
        return (k * math.log(p) if k else 0.0) + ((n - k) * math.log(1 - p) if n - k else 0.0)
    if n1 == 0 or n2 == 0:
        return 0.0
    p, p1, p2 = (a + b) / (n1 + n2), a / n1, b / n2
    if p in (0.0, 1.0):
        return 0.0
    return 2 * (ll(a, n1, p1) + ll(b, n2, p2) - ll(a, n1, p) - ll(b, n2, p))

def weights(train, text, concepts):
    """term weights per concept: support * ln(lift), terms in >= 2 of its records."""
    N = len(train)
    df_all = collections.Counter()
    df_c = {c: collections.Counter() for c in concepts}
    n_c = collections.Counter()
    for rid, cs in train:
        ts = set(text[rid])
        df_all.update(ts)
        for c in cs:
            n_c[c] += 1
            df_c[c].update(ts)
    W = {}
    for c in concepts:
        w = {}
        for t, a in df_c[c].items():
            if a < MIN_SUPPORT or n_c[c] == 0:
                continue
            lift = (a / n_c[c]) / (df_all[t] / N)
            if lift > 1.0 and g2(a, n_c[c], df_all[t] - a, N - n_c[c]) >= MIN_G2:
                w[t] = (a / n_c[c]) * math.log(lift)
        W[c] = w
    return W

def classify(W, tokens):
    tokens = set(tokens)
    sc = {c: sum(w.get(t, 0.0) for t in tokens) for c, w in W.items()}
    best = max(sc.values()) if sc else 0.0
    return [c for c, s in sc.items() if s == best] if best > 0 else []

def label_only(concepts, tokens):
    tokens = set(tokens)
    sc = {c: len(tokens & set(toks(c))) for c in concepts}
    best = max(sc.values()) if sc else 0
    return [c for c, s in sc.items() if s == best] if best > 0 else []

def credit(pred, truth):
    """1/k for a k-way tie containing a right answer; 0 otherwise."""
    return (1.0 / len(pred)) if pred and (set(pred) & truth) else 0.0

def evaluate(items, text, concepts, folds=5, seed=42):
    rnd = random.Random(seed)
    items = items[:]
    rnd.shuffle(items)
    acc = collections.Counter()
    n = 0
    for f in range(folds):
        test = items[f::folds]
        train = [x for i, x in enumerate(items) if i % folds != f]
        W = weights(train, text, concepts)
        for rid, cs in test:
            n += 1
            t = text[rid]
            masked = [x for x in t if not any(x in toks(c) for c in concepts)]
            acc["label_only"] += credit(label_only(concepts, t), cs)
            acc["record_words"] += credit(classify(W, t), cs)
            acc["record_words_masked"] += credit(classify(W, masked), cs)
            acc["label_only_masked"] += credit(label_only(concepts, masked), cs)
    maj = collections.Counter(c for _, cs in items for c in cs).most_common(1)[0][1] / len(items)
    return n, maj, {k: v / n for k, v in acc.items()}

def main():
    args = sys.argv[1:]
    heads, out, top, guesses = [], None, 8, []
    i = 0
    while i < len(args):
        if args[i] == "--json": out = args[i + 1]; i += 2
        elif args[i] == "--top": top = int(args[i + 1]); i += 2
        elif args[i] == "--guess": guesses.append(args[i + 1]); i += 2
        elif args[i] == "--min-support": globals()["MIN_SUPPORT"] = int(args[i + 1]); i += 2
        elif args[i] == "--min-g2": globals()["MIN_G2"] = float(args[i + 1]); i += 2
        else: heads.append(args[i]); i += 1
    report = []
    for head in heads:
        got = load(head)
        if not got:
            continue
        text, fields, alias = got
        for node, by_rid in sorted(fields.items(), key=lambda kv: -len(kv[1])):
            items = [(r, cs) for r, cs in by_rid.items()]
            concepts = sorted({c for _, cs in items for c in cs})
            name = alias.get(node, node)
            row = dict(head=os.path.basename(head.rstrip("/")), field=name, records=len(items), concepts=len(concepts))
            distinct_text = len({" ".join(text[r]) for r, _ in items})
            row["distinct_texts"] = distinct_text
            if len(concepts) < 2 or len(items) < 20:
                row["skipped"] = "fewer than 2 concepts or 20 records"
                report.append(row); continue
            n, maj, acc = evaluate(items, text, concepts)
            row.update(majority=round(maj, 3), **{k: round(v, 3) for k, v in acc.items()})
            # The gate a head would apply: publish a field's words only if they
            # beat always answering the commonest concept, on held-out records.
            row["publish"] = acc["record_words_masked"] > maj
            W = weights(items, text, concepts)
            row["words"] = {}
            for c in concepts:
                own = set(toks(c))
                ws = sorted(((w, t) for t, w in W[c].items() if t not in own), reverse=True)[:top]
                row["words"][c] = [t for _, t in ws]
            row["guesses"] = {}
            for g in guesses:
                f, _, q = g.partition("=")
                if f == name:
                    row["guesses"][q] = {"record_words": classify(W, toks(q)), "label_only": label_only(concepts, toks(q))}
            report.append(row)
    for r in report:
        if "skipped" in r:
            print(f"-- {r['head']}/{r['field']}: {r['records']} records, {r['concepts']} concepts: skipped ({r['skipped']})")
            continue
        print(f"\n== {r['head']} / {r['field']}: {r['records']} records, {r['concepts']} concepts, "
              f"{r['distinct_texts']} distinct texts")
        print(f"   held-out top-1: majority {r['majority']:.2f} | label words only {r['label_only']:.2f} | "
              f"record words {r['record_words']:.2f}")
        print(f"   with the label's own words removed from the text: label only {r['label_only_masked']:.2f} | "
              f"record words {r['record_words_masked']:.2f}   -> {'PUBLISH' if r['publish'] else 'withhold'}")
        for c, ws in r["words"].items():
            print(f"     {c:<28} {', '.join(ws)}")
        for q, a in r["guesses"].items():
            print(f"   guess {q!r}: record words -> {a['record_words']}; label only -> {a['label_only']}")
    if out:
        json.dump(report, open(out, "w"), indent=1, ensure_ascii=False)

if __name__ == "__main__":
    main()
