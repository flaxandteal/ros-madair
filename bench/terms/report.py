#!/usr/bin/env python3
"""Turn results/<domain>.json.gz into Markdown tables: results/<domain>.md."""
import gzip, json, os, sys
import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
EPS = 1e-6

def bare(c): return c.endswith("bare")
def ctx_homo(c): return c.startswith(("homo-", "gold-")) and not bare(c) and not c.endswith("para")

def load(domain):
    return json.load(gzip.open(os.path.join(HERE, "results", domain + ".json.gz"), "rt"))

def cell(rs, qs, kind):
    if not rs:
        return ""
    if kind == "top1":
        v = [(r["top1"] if bare(q["cls"]) else r["rank"] == 1) for r, q in zip(rs, qs)]
    elif kind == "top5":
        v = [(r["allk"] if bare(q["cls"]) else r["rank"] <= 5) for r, q in zip(rs, qs)]
    else:
        v = [1.0 / r["rank"] for r in rs]
    return "%.2f" % np.mean(v)

def table(D, methods, kind, split=None):
    qs = D["queries"]
    classes = []
    for q in qs:
        if q["cls"] not in classes: classes.append(q["cls"])
    idx = {c: [i for i, q in enumerate(qs) if q["cls"] == c and (split is None or q["split"] == split)] for c in classes}
    out = ["| method | " + " | ".join("%s (%d)" % (c, len(idx[c])) for c in classes) + " | macro |",
           "|---|" + "---:|" * (len(classes) + 1)]
    for m in methods:
        rs = D["results"][m]
        cells = [cell([rs[i] for i in idx[c]], [qs[i] for i in idx[c]], kind) for c in classes]
        vals = [float(x) for x in cells if x]
        out.append("| %s | %s | **%.2f** |" % (m, " | ".join(cells), np.mean(vals)))
    return "\n".join(out)

def group_of(c):
    if c.endswith("bare"): return "bare"
    if c.endswith("para") or c == "s-graph": return "describe"
    if c == "s-onto": return "onto"
    if c.startswith(("homo-", "gold-", "s-flat", "s-struct")): return "context"
    return "name"

GROUP_DOC = ("Groups: **name** = the label itself, a synonym, a misspelling, or label + hint on a non-homonym (schema: misspelt names); "
             "**context** = a homonym (or a node name that exists in several places) with a flat, structured or path hint; "
             "**bare** = a bare homonym (top-1: the top candidate is one of the senses; top-5: the senses fill the top places and nothing else ties); "
             "**describe** = blind paraphrase with none of the label's words; **onto** = anchored on an ontology class/property label (schema only).")

def group_table(D, methods, split=None):
    qs = D["queries"]; groups = [g for g in ("name", "context", "bare", "describe", "onto") if any(group_of(q["cls"]) == g for q in qs)]
    idx = {g: [i for i, q in enumerate(qs) if group_of(q["cls"]) == g and (split is None or q["split"] == split)] for g in groups}
    head = " | ".join("%s (%d) top-1 | top-5" % (g, len(idx[g])) for g in groups)
    out = ["| method | " + head + " | mean top-1 |", "|---|" + "---:|" * (2 * len(groups) + 1)]
    for m in methods:
        rs = D["results"][m]; cells = []; t1 = []
        for g in groups:
            a = cell([rs[i] for i in idx[g]], [qs[i] for i in idx[g]], "top1"); b = cell([rs[i] for i in idx[g]], [qs[i] for i in idx[g]], "top5")
            cells += [a, b]; t1.append(float(a))
        out.append("| %s | %s | **%.2f** |" % (m, " | ".join(cells), np.mean(t1)))
    return "\n".join(out)

def sens_table(D, m):
    g = D["sensitivity"][m]
    lams = sorted({float(k.split(",")[0]) for k in g}); gams = sorted({float(k.split(",")[1]) for k in g})
    out = ["| λ (hierarchy weight) | " + " | ".join("γ=%s" % x for x in gams) + " |", "|---:|" + "---:|" * len(gams)]
    for l in lams:
        out.append("| %s | %s |" % (l, " | ".join("%.2f / %.2f" % (g["%s,%s" % (l, x)]["context"], g["%s,%s" % (l, x)]["name"]) for x in gams)))
    return "\n".join(out)

# ---------------------------------------------------------------- ambiguity rules
def tied_set(r, rule, d):
    near = r["near"]
    s1, l1 = near[0][1], near[0][2]
    if rule == "margin":
        return [x[0] for x in near if x[1] >= s1 - d - EPS]
    if rule == "leaftie":      # same leaf evidence as the top AND context does not separate them
        return [x[0] for x in near if x[1] >= s1 - d - EPS and x[2] >= l1 - 0.02]
    if rule == "snr":          # bonn-like: keep candidates whose signal-to-noise is within a ratio of the top's
        z1 = (s1 - r["mu"]) / max(r["sd"], 1e-9)
        return [x[0] for x in near if (x[1] - r["mu"]) / max(r["sd"], 1e-9) >= d * z1 - EPS]

def amb_metrics(D, m, rule, d, split=None):
    acc = {"bare_flag": [], "bare_complete": [], "bare_exact": [], "ctx_resolved": [], "ctx_flag": [],
           "control_flag": [], "para_flag": []}
    for r, q in zip(D["results"][m], D["queries"]):
        if split and q["split"] != split:
            continue
        Tset = set(tied_set(r, rule, d)); tg = set(q["tix"]); c = q["cls"]
        flag = len(Tset) > 1
        if bare(c):
            acc["bare_flag"].append(flag)
            acc["bare_complete"].append(flag and tg <= Tset)
            acc["bare_exact"].append(flag and tg == Tset)
        elif ctx_homo(c):
            acc["ctx_resolved"].append(r["rank"] == 1 and not flag)
            acc["ctx_flag"].append(flag)
        elif c.endswith("para") or c in ("s-graph",):
            acc["para_flag"].append(flag)
        else:
            acc["control_flag"].append(flag)
    return {k: (float(np.mean(v)) if v else float("nan")) for k, v in acc.items()}

GRID = {"margin": [0.0, 0.005, 0.01, 0.02, 0.03, 0.05, 0.08], "leaftie": [0.0, 0.005, 0.01, 0.02, 0.03, 0.05, 0.08],
        "snr": [0.995, 0.99, 0.98, 0.97, 0.95, 0.9]}

def amb_table(D, methods):
    has_ctx = any(ctx_homo(q["cls"]) for q in D["queries"])
    def obj(a):
        return a["bare_complete"] + (a["ctx_resolved"] if has_ctx else 0) - a["control_flag"]
    out = ["| method | rule | threshold (picked on dev) | bare: flagged | bare: all senses in set | bare: set exactly the senses | "
           "contextual homonym: right and not flagged | controls falsely flagged | paraphrases flagged |",
           "|---|---|---:|---:|---:|---:|---:|---:|---:|"]
    for m in methods:
        for rule in ("margin", "leaftie", "snr"):
            best = max(GRID[rule], key=lambda d: obj(amb_metrics(D, m, rule, d, "dev")))
            a = amb_metrics(D, m, rule, best)
            out.append("| %s | %s | %s | %.2f | %.2f | %.2f | %s | %.2f | %.2f |" % (
                m, rule, best, a["bare_flag"], a["bare_complete"], a["bare_exact"],
                ("%.2f" % a["ctx_resolved"]) if has_ctx else "n/a", a["control_flag"], a["para_flag"]))
    return "\n".join(out)

def amb_sweep(D, m, rule):
    out = ["| threshold | bare: all senses in set | bare: exact set | contextual: right, not flagged | controls flagged | paraphrases flagged |",
           "|---:|---:|---:|---:|---:|---:|"]
    for d in GRID[rule]:
        a = amb_metrics(D, m, rule, d)
        out.append("| %s | %.2f | %.2f | %.2f | %.2f | %.2f |" % (d, a["bare_complete"], a["bare_exact"], a["ctx_resolved"],
                                                             a["control_flag"], a["para_flag"]))
    return "\n".join(out)

# ---------------------------------------------------------------- failures
def leaf_of(p): return p.split(" > ")[-1].strip().lower()

def failure_kinds(D, m):
    it = D["items"]; k = {"tied with another holder of the label": 0, "wrong sense (same label)": 0, "co-hyponym (sibling)": 0, "ancestor/descendant": 0, "other": 0}
    ex = {x: [] for x in k}
    n = 0
    for r, q in zip(D["results"][m], D["queries"]):
        if bare(q["cls"]) or r["rank"] == 1:
            continue
        n += 1
        top = it[str(r["top"][0][0])]["path"]; tps = [it[str(t)]["path"] for t in q["tix"]]
        if r["top"][0][0] in q["tix"]: kind = "tied with another holder of the label"   # pessimistic tie
        elif any(leaf_of(top) == leaf_of(t) for t in tps): kind = "wrong sense (same label)"
        elif any(top.rsplit(" > ", 1)[0] == t.rsplit(" > ", 1)[0] for t in tps): kind = "co-hyponym (sibling)"
        elif any(t.startswith(top + " > ") or top.startswith(t + " > ") for t in tps): kind = "ancestor/descendant"
        else: kind = "other"
        k[kind] += 1
        ex[kind].append((q, top, r["rank"]))
    return n, k, ex

def short(p, n=4):
    parts = p.split(" > ")
    return p if len(parts) <= n else parts[0] + " > … > " + " > ".join(parts[-(n - 1):])

def qtxt(q):
    return "`%s`" % q["q"] + (" + ctx `%s`" % q["ctx"] if q["ctx"] else "")

def failures(D, methods, per=4):
    out = ["| method | failures (non-bare) | right answer tied with another concept | wrong sense, same label | co-hyponym (sibling) | ancestor / descendant | other |", "|---|---:|---:|---:|---:|---:|---:|"]
    exs = []
    for m in methods:
        n, k, ex = failure_kinds(D, m)
        out.append("| %s | %d | %d | %d | %d | %d | %d |" % (m, n, *k.values()))
        lines = []
        for kind in ("tied with another holder of the label", "wrong sense (same label)", "co-hyponym (sibling)", "ancestor/descendant", "other"):
            for q, top, rank in ex[kind][:per if kind != "other" else 3]:
                lines.append("  - %s [%s] → returned *%s* (%s); right answer at rank %d" % (qtxt(q), q["cls"], short(top), kind, rank))
        exs.append("- **%s**\n%s" % (m, "\n".join(lines)))
    return "\n".join(out) + "\n\n" + "\n".join(exs)

def show_cases(D, methods, pred, k=3):
    it = D["items"]; out = []
    for qi, q in enumerate(D["queries"]):
        if not pred(q):
            continue
        out.append("\n**%s** [%s] — expected: %s\n" % (qtxt(q), q["cls"], "; ".join(short(it[str(t)]["path"]) for t in q["tix"])))
        out.append("| method | rank | top candidates (score = leaf + λ·context) |"); out.append("|---|---:|---|")
        for m in methods:
            r = D["results"][m][qi]
            tops = "<br>".join("%s%s  %.3f (leaf %.2f, ctx %.2f)" % ("✔ " if t[0] in q["tix"] else "", short(it[str(t[0])]["path"]), t[1], t[2], t[3])
                               for t in r["top"][:k])
            rk = ("all senses tied on top" if r["allk"] else "top is a sense" if r["top1"] else "miss") if bare(q["cls"]) else str(r["rank"])
            out.append("| %s | %s | %s |" % (m, rk, tops))
    return "\n".join(out)

def routing(D, methods):
    qs = D["queries"]; classes = []
    for q in qs:
        if q["cls"] not in classes: classes.append(q["cls"])
    out = ["| method | tau | " + " | ".join(classes) + " |", "|---|---:|" + "---:|" * len(classes)]
    for m in methods:
        rs = D["results"][m]
        out.append("| %s | %s | %s |" % (m, D["params"][m]["tau"], " | ".join(
            "%.2f" % np.mean([r.get("route") == "def" for r, q in zip(rs, qs) if q["cls"] == c]) for c in classes)))
    return "\n".join(out)

def main(domain):
    D = load(domain)
    ms = list(D["results"])
    def switched(m): return any(x in m for x in ("+alt", "+onto"))
    def chan(m): return "routed" in m or " def" in m
    base = [m for m in ms if not switched(m) and not chan(m)]
    sw = [m for m in ms if chan(m) or switched(m) or m.endswith(("(i) leaf", "(iii) compose", "(iv) hybrid", "lex-leaf", "lex-path"))]
    cand = ["C lex-path+alt", "C lex-path+alt+onto", "C routed lex-path+alt → bm25", "C routed lex-path+alt+onto → bm25",
            "A static (ii) bag-bonn", "A static (ii) bag-leafheavy+lex", "A static (iv) hybrid+alt", "A static (iv) hybrid+alt+onto",
            "A static routed hybrid+alt → def", "A static routed hybrid+alt+onto → def",
            "B bge (i) leaf+alt", "B bge (ii) path-short+lex", "B bge (ii) path-short+lex+onto", "B bge (iii) compose+alt", "B bge (iii) compose+alt+onto",
            "B bge (iv) hybrid", "B bge (iv) hybrid+alt", "B bge (iv) hybrid+alt+onto",
            "B bge routed hybrid+alt → def", "B bge routed hybrid+alt+onto → def"]
    if domain == "schema":
        cand = [m for m in cand if "+onto" in m or m in ("A static (ii) bag-bonn", "B bge (iv) hybrid", "B bge (iv) hybrid+alt")]
    key = [m for m in cand if m in ms]
    o = ["# Term-resolution spike — %s results" % domain, "",
         "%d items, %d queries (%d dev / %d test). Generated by `report.py`; do not edit." % (
             D["n_items"], len(D["queries"]), sum(q["split"] == "dev" for q in D["queries"]), sum(q["split"] == "test" for q in D["queries"])),
         "", "Ranks are pessimistic: a tie between a right and a wrong candidate counts as wrong.",
         "For `*-bare` classes top-1 means \"the top candidate is one of the senses\" and top-5 means \"all senses occupy the top places, nothing else tied or above\".",
         "Parameters were picked on the dev half; the test-half table is the one to trust.", "",
         "## Headline: by query group, all queries", "", GROUP_DOC, "", group_table(D, ms), "",
         "## Headline: by query group, TEST half only", "", group_table(D, ms, "test"), "",
         "## Top-1 by class, all queries (no alt labels, no notes)", "", table(D, base, "top1"), "",
         "## Top-1, TEST half only", "", table(D, base, "top1", "test"), "",
         "## Top-5, all queries", "", table(D, base, "top5"), "",
         "## MRR, all queries", "", table(D, base, "mrr"), "",
         "## Switches (alt labels, notes, ontology labels): top-1, all queries", "", table(D, sw, "top1"), "",
         "## Switches: top-1, TEST half", "", table(D, sw, "top1", "test"), "",
         "## Switches: top-5, all queries", "", table(D, sw, "top5"), "",
         "## Tuned parameters", "", "| method | parameters |", "|---|---|"]
    o += ["| %s | `%s` |" % (m, json.dumps(D["params"][m])) for m in ms]
    o += ["", "## Ambiguity rules", "",
          "`margin`: every candidate within δ of the top score. `leaftie`: within δ of the top score AND with the same leaf evidence (±0.02) as the top. "
          "`snr`: bonn-like, candidates whose (score − mean)/sd is at least ρ times the top's. Threshold chosen on dev, numbers over all queries.", "",
          amb_table(D, key), ""]
    for m in ("B bge (iv) hybrid+alt", "B bge (iv) hybrid+alt+onto", "A static (iv) hybrid+alt", "C lex-path+alt"):
        if m in ms:
            o += ["### Sweep: `%s`, rule `leaftie`" % m, "", amb_sweep(D, m, "leaftie"), "",
                  "### Sweep: `%s`, rule `margin`" % m, "", amb_sweep(D, m, "margin"), ""]
    for m in D.get("sensitivity", {}):
        if "+alt" in m and ("onto" in m or domain == "concepts"):
            o += ["## Hierarchy weight is a query-time knob: `%s`" % m, "",
                  "Top-1 on the **context** group / on the **name** group, all queries, other parameters fixed at their tuned values. λ=0 is \"no hierarchy\".", "", sens_table(D, m), ""]
    o += ["## Routing: share of each class sent to the definition channel", "", routing(D, [m for m in ms if "routed" in m]), ""]
    o += ["## Failure kinds (top-1 wrong, non-bare queries)", "", failures(D, key), ""]
    if domain == "concepts":
        o += ["## The Gold cases", "", "Third sense (`plastic > by colour > gold`) is the SYNTHETIC graft.", "",
              show_cases(D, key, lambda q: q["cls"].startswith("gold-")), ""]
        o += ["## A sample of real homonym cases", "",
              show_cases(D, key, lambda q: q["q"].split("/")[-1].lower().split()[0] in ("slate", "ash", "vellum") and q["cls"].startswith("homo-")), ""]
    else:
        o += ["## Sample schema cases", "",
              show_cases(D, key, lambda q: q["cls"] in ("s-struct", "s-bare", "s-onto") and (q["q"] in ("name", "notes", "E57 Material", "E41 Appellation", "updater name", "P82a begin of the begin"))), ""]
    if D.get("timing"):
        o += ["## Index build time (this machine, CPU)", "", "```", json.dumps(D["timing"]), "```", ""]
    if D.get("oov"):
        o += ["## Static-vector out-of-vocabulary (full 1M-word table)", "", "| text kind | distinct tokens | OOV | examples |", "|---|---:|---:|---|"]
        for k, v in D["oov"].items():
            o.append("| %s | %d | %d (%.1f%%) | %s |" % (k, v["seen"], len(v["oov"]), 100.0 * len(v["oov"]) / max(1, v["seen"]), ", ".join(v["oov"][:14])))
    open(os.path.join(HERE, "results", domain + ".md"), "w").write("\n".join(o) + "\n")
    print("wrote results/%s.md" % domain)

if __name__ == "__main__":
    for d in sys.argv[1:] or ["concepts", "schema"]:
        main(d)
