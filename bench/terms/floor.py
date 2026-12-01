#!/usr/bin/env python3
"""Choose a model's similarity floor from `vector_eval grid` output.

  cargo run --release -p ros-madair-resolve --example vector_eval -- grid <vectors.tsv> > grid.tsv
  python3 bench/terms/floor.py grid.tsv [--slack 1]

The rule (the one `Floor::for_model("BAAI/bge-small-en-v1.5")` was chosen by):
among the (label floor, note floor) pairs at which offered@10 is no more than
`slack` queries (default 1) under the no-floor figure on EACH of: all concept
queries, blind descriptions, all schema queries, fields by meaning; take the
pair with the most guesses that have no right answer answered "nothing close"
(vocabulary + schema); on a tie the LOWEST floors (the least withheld).

Prints the no-floor row, the chosen row, and the frontier: from the most
"nothing close" down, each pair that loses fewer right answers (summed over
the four guarded sets) than every pair above it. That is the trade-off curve. The floor is then given to the server in the model's
rm-embed.json (floor_label, floor_note), or compiled into Floor::for_model.
"""
import sys

def main():
    a = sys.argv[1:]
    if not a:
        print(__doc__); sys.exit(2)
    slack = int(a[a.index("--slack") + 1]) if "--slack" in a else 1
    lines = [l.rstrip("\n") for l in open(a[0])]
    model = lines[0][2:] if lines[0].startswith("#") else "?"
    head = lines[1].split("\t")
    rows = [dict(zip(head, map(float, l.split("\t")))) for l in lines[2:]]
    base = rows[0]
    guarded = ["concepts", "descriptions", "schema", "fields"]
    neg = lambda r: r["none_nothing"] + r["s_none_nothing"]
    lost = lambda r: sum(max(0, base[k + "_at10"] - r[k + "_at10"]) for k in guarded)
    gain = lambda r: sum(r[k + "_at10"] - base[k + "_at10"] for k in ["concepts", "schema"])
    ok = [r for r in rows[1:] if all(r[k + "_at10"] >= base[k + "_at10"] - slack for k in guarded)]
    def show(tag, r):
        print(f"{tag:8s} label {r['label']:.2f} note {r['note']:.2f} | offered@10: concepts {r['concepts_at10']:.0f}/{r['concepts_n']:.0f}"
              f" descriptions {r['descriptions_at10']:.0f}/{r['descriptions_n']:.0f} synonyms {r['synonyms_at10']:.0f}/{r['synonyms_n']:.0f}"
              f" schema {r['schema_at10']:.0f}/{r['schema_n']:.0f} fields {r['fields_at10']:.0f}/{r['fields_n']:.0f}"
              f" | junk-only lists {r['concepts_junk']:.0f}+{r['schema_junk']:.0f}, nothing listed wrongly {r['concepts_nothing']:.0f}+{r['schema_nothing']:.0f}"
              f" | nothing close, rightly: {r['none_nothing']:.0f}/{r['none_unmatched']:.0f} + {r['s_none_nothing']:.0f}/{r['s_none_unmatched']:.0f}")
    print(f"{model}; slack {slack}")
    show("no floor", base)
    if not ok:
        print("no pair is within the slack on every guarded set"); return
    best = max(ok, key=lambda r: (neg(r), -r["label"] - r["note"]))
    show("CHOSEN", best)
    print("frontier (pairs no other pair beats on both right answers kept and nothing-close):")
    seen = {}
    for r in rows[1:]:
        k = neg(r)
        if k not in seen or (lost(r), -gain(r)) < (lost(seen[k]), -gain(seen[k])):
            seen[k] = r
    best_lost = None
    for k in sorted(seen, reverse=True):
        r = seen[k]
        if best_lost is None or lost(r) < best_lost:
            best_lost = lost(r)
            show(f"  {k:.0f}", r)

if __name__ == "__main__":
    main()
