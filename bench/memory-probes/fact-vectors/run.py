#!/usr/bin/env python3
"""run.py : the fact-vector probe (see DESIGN.md). Reads what enumerate_pairs.py wrote.

  run.py embed     write every text to embed, run RM's embedder on it, check parity with the head
  run.py eval      every figure -> <data>/memory-probes/fact-vectors/results.json and report.txt

The embedder is `embed_lines` (crates/ros-madair-embed/examples), found at RM_EMBED_LINES or
target/release/examples/embed_lines.
"""
import os, sys, json, glob, math, re, hashlib, subprocess, collections, unicodedata
import numpy as np
from common import OUT, HEAD, GRAPHS, MODEL, REPO, LAYERS
from cues import CUES

EMBED = os.environ.get("RM_EMBED_LINES", os.path.join(REPO, "target", "release", "examples", "embed_lines"))
LABEL_FLOOR = 0.74
PREFIX = json.load(open(os.path.join(MODEL, "rm-embed.json"))).get("query_prefix_note", "")
STOP = set(("a an the of and or for to in on at by with from as is are was were be been it its that this "
            "these those which who whom what when where how why used use using made make such into over under than then "
            "there their his her our your my not no so very can could would should may might also only any some each "
            "other between before after during about against through while one two something someone thing").split())


# ---------------------------------------------------------------- the candidate pairs
def words(alias):
    return alias.replace("_", " ")


def crm(uri):
    """`…/E21_Person` -> `Person`; `…/P67i_is_referred_to_by` -> `is referred to by`."""
    if not uri:
        return ""
    return " ".join(uri.rstrip("/").split("/")[-1].split("_")[1:])


def load():
    import duckdb
    con = duckdb.connect()
    coll = collections.defaultdict(list)
    for c, k, t in con.sql(f"select collection_id, kind, text from '{HEAD}/concept_labels.parquet' order by all").fetchall():
        if k == "pref":
            coll[c].append(t)
    P = json.load(open(os.path.join(OUT, "pairs.json")))
    facts = [json.loads(l) for l in open(os.path.join(OUT, "facts.jsonl"))]
    pairs = {}
    for f in sorted(glob.glob(os.path.join(GRAPHS, "*.json"))):
        g = json.load(open(f))
        g = g["graph"][0] if "graph" in g else g
        model = g["name"]["en"]
        mclass = crm(next(n for n in g["nodes"] if n.get("istopnode")).get("ontologyclass"))
        for n in g["nodes"]:
            if n["datatype"] in ("concept", "concept-list"):
                for label in coll[(n.get("config") or {}).get("rdmCollection")]:
                    pid = f"{model}.{n['alias']}={label}"
                    pairs[pid] = {"id": pid, "model": model, "field": n["alias"], "label": label, "kind": "concept",
                                  "mclass": mclass, "prop": crm(n.get("parentproperty")), "declared": True}
    for r in facts:
        pid = f"{r['model']}.{r['field']}={r['shown']}"
        if r["kind"] == "concept":
            assert pid in pairs, pid
        elif (r["datatype"] == "string" and r["field"] not in ("name", "description") and isinstance(r["shown"], str)
              and len(r["shown"]) <= 24 and len(r["shown"].split()) <= 3):
            n = P["fields"][r["node"]]
            pairs.setdefault(pid, {"id": pid, "model": r["model"], "field": r["field"], "label": r["shown"], "kind": "string",
                                   "mclass": crm(n.get("model_class")), "prop": crm(n.get("property")), "declared": False})
            r["kind2"] = "string-pair"
    used = {p["id"] for p in P["pairs"]}
    for p in pairs.values():
        p["used"] = p["id"] in used
        p["T0"] = p["label"]
        p["T1"] = f"{p['model']} {words(p['field'])}: {p['label']}"
        p["T2"] = f"{p['label']} ({words(p['field'])} of {p['model']})"
        p["T3"] = f"{p['model']} ({p['mclass']}) {words(p['field'])} ({p['prop']}): {p['label']}"
        p["F"] = f"{p['model']} {words(p['field'])}"
        p["A"] = words(p["field"])
    return P, facts, pairs


MINIMAL = [  # (cue, right, foil): pairs differing only in the field. Added after the design was committed.
    ("oily hair", "PC.hair=Oily", "PC.skin=Oily"), ("oily skin", "PC.skin=Oily", "PC.hair=Oily"),
    ("filthy clothes", "PC.clothing=Filthy", "PC.hair=Filthy"), ("filthy hair", "PC.hair=Filthy", "PC.clothing=Filthy"),
    ("a short route", "Route.distance=Short", "PC.physique=Short"), ("a short person", "PC.physique=Short", "Route.distance=Short"),
    ("long hair", "PC.hair=Long", "Route.distance=Long"), ("a long road", "Route.distance=Long", "PC.hair=Long"),
    ("greasy locks", "PC.hair=Oily", "PC.skin=Oily"), ("a greasy complexion", "PC.skin=Oily", "PC.hair=Oily"),
    ("grimy garments", "PC.clothing=Filthy", "PC.hair=Filthy"), ("matted, dirty locks", "PC.hair=Filthy", "PC.clothing=Filthy"),
    ("a brief trip", "Route.distance=Short", "PC.physique=Short"), ("a small man", "PC.physique=Short", "Route.distance=Short"),
]
LINK_PROBE = ["L05", "N09", "N12", "S07", "N08"]


def link_pairs(facts):
    out = {}
    for r in facts:
        if r["kind"] == "link" and r["source"] in ("base", "cap-wren"):
            out[f"{r['model']} {words(r['field'])}: {r['shown']}"] = 1
    return sorted(out)


def clauses(cue):
    """A paragraph cut at punctuation and at " and "; pieces of two words or more. Added after the
    design was committed, when the paragraph cues turned out to score below every floor."""
    out = [p.strip() for p in re.split(r"[.;:,]| and ", cue) if len(p.split()) >= 2]
    return out or [cue]


def texts(pairs, facts):
    t = set()
    for p in pairs.values():
        t.update(p[k] for k in ("T0", "T1", "T2", "T3", "F", "A"))
        t.add(p["model"])
    for c in CUES:
        t.add(c["cue"]); t.add(PREFIX + c["cue"]); t.update(clauses(c["cue"]))
    t.update(m[0] for m in MINIMAL)
    t.update(link_pairs(facts))
    return sorted(t)


def key(s):
    return hashlib.sha256(s.encode()).hexdigest()[:32]


def cmd_embed():
    P, facts, pairs = load()
    T = texts(pairs, facts)
    src = os.path.join(OUT, "texts.jsonl")
    with open(src, "w") as f:
        for s in T:
            f.write(json.dumps(s, ensure_ascii=False) + "\n")
    subprocess.run([EMBED, MODEL, src, os.path.join(OUT, "vectors")], check=True)
    V = vectors()
    # parity with the head's own vector file: the label channel rows for the concept labels
    import duckdb
    head = {k: np.array(v, dtype=np.int16) for k, v in duckdb.connect().sql(
        f"select key, vec from '{HEAD}/terms_vectors.parquet' where channel = 'label'").fetchall()}
    labels = sorted({p["T0"] for p in pairs.values() if p["kind"] == "concept"})
    same = diff1 = worse = missing = 0
    mincos = 1.0
    for s in labels:
        if key(s) not in head:
            missing += 1
            continue
        mine = np.round(V[s] * 127).astype(np.int16)
        d = np.abs(mine - head[key(s)]).max()
        same += d == 0; diff1 += d == 1; worse += d > 1
        h = head[key(s)].astype(np.float64)
        mincos = min(mincos, float(V[s] @ (h / np.linalg.norm(h))))
    held = {k: sum(key(p[k]) in head for p in pairs.values() if p["kind"] == "concept") for k in ("T0", "T1", "F", "A")}
    par = {"labels": len(labels), "identical_int8": int(same), "off_by_one_somewhere": int(diff1), "worse": int(worse),
           "not_in_head_file": missing, "min_cosine_with_head_row": mincos,
           "strings_the_head_already_has_vectors_for (of %d concept pairs)" % sum(p["kind"] == "concept" for p in pairs.values()): held,
           "seconds": json.load(open(os.path.join(OUT, "vectors.json")))["seconds"], "texts": len(T)}
    json.dump(par, open(os.path.join(OUT, "parity.json"), "w"), indent=1)
    print(json.dumps(par, indent=1))


def vectors():
    T = [json.loads(l) for l in open(os.path.join(OUT, "texts.jsonl"))]
    meta = json.load(open(os.path.join(OUT, "vectors.json")))
    M = np.fromfile(os.path.join(OUT, "vectors.f32"), dtype="<f4").reshape(meta["n"], meta["dim"]).astype(np.float64)
    return dict(zip(T, M))


def q8(v):
    """As a head stores it, then as a reader uses it: int8, renormalised."""
    x = np.round(v * 127)
    return x / np.linalg.norm(x)


def unit(v):
    return v / np.linalg.norm(v)


# ---------------------------------------------------------------- pair forms
def forms(pairs, ids, V):
    S = lambda k: np.stack([q8(V[pairs[i][k]]) for i in ids])
    T0, F, A = S("T0"), S("F"), S("A")
    out = {"T0 value only": T0, "T1 phrase": S("T1"), "T2 phrase": S("T2"), "T3 phrase+CIDOC": S("T3")}
    for w in (0.3, 0.5, 0.7):
        out["sum w=%.1f" % w] = np.stack([unit(w * f + (1 - w) * c) for f, c in zip(F, T0)])
    out["sum alias w=0.5"] = np.stack([unit(0.5 * a + 0.5 * c) for a, c in zip(A, T0)])
    return out


def toks(s):
    s = re.sub(r"([a-z0-9])([A-Z])", r"\1 \2", s)
    s = "".join(ch for ch in unicodedata.normalize("NFKD", s) if not unicodedata.combining(ch)).lower()
    out = []
    for t in re.split(r"[^a-z0-9]+", s):
        if not t:
            continue
        if len(t) > 3 and t.endswith("s") and not t.endswith("ss"):
            t = t[:-1]
        if t not in STOP:
            out.append(t)
    return out


def word_scores(pairs, ids, cue):
    ph = [set(toks(pairs[i]["T1"])) for i in ids]
    val = [set(toks(pairs[i]["label"])) for i in ids]
    df = collections.Counter(t for p in ph for t in p)
    idf = {t: math.log(1 + len(ids) / d) for t, d in df.items()}
    q = set(toks(cue))
    s = np.array([sum(idf[t] for t in p & q) / max(sum(idf[t] for t in p), 1e-9) if (v & q) else 0.0 for p, v in zip(ph, val)])
    return s


# ---------------------------------------------------------------- pair-level metrics
def pair_metrics(ids, s, right, ok, floor):
    """Pessimistic at ties: a wrong pair with the same score is placed first."""
    R = [i for i, p in enumerate(ids) if p in right]
    W = [i for i, p in enumerate(ids) if p not in right and p not in ok]
    wrong_top = max(s[W]) if W else 0.0
    m = {"top_wrong": float(wrong_top), "top": ids[int(np.argmax(s))], "top_score": float(s.max()),
         "over_floor": int((s >= floor).sum()), "wrong_over_floor": int(sum(s[i] >= floor for i in W)),
         "over_label_floor": int((s >= LABEL_FLOOR).sum())}
    if not R:
        return m
    Rs = set(R)
    order = sorted(W + R, key=lambda i: (-s[i], i in Rs))
    rk = [n + 1 for n, i in enumerate(order) if i in Rs]
    best = max(s[R])
    m.update({"n_right": len(R), "rank": rk[0] if best > 0 else None,
              "top5": sum(r <= 5 for r in rk) if best > 0 else 0, "top10": sum(r <= 10 for r in rk) if best > 0 else 0,
              "margin_low": float(min(s[R]) - wrong_top), "margin_best": float(best - wrong_top),
              "right_over_floor": int(sum(s[i] >= floor for i in R)), "best_right": float(best)})
    return m


def handled(m, floor):
    if "n_right" not in m:
        return m["top_score"] < floor
    # the top pair is right or ok: no wrong pair scores as much as the top score
    return m["top_score"] >= floor and m["top_wrong"] < m["top_score"]


def choose_floor(tops):
    """tops: per cue of half A (has_right, top_score, top_wrong). The middle of the best run."""
    grid = [round(0.50 + 0.01 * i, 2) for i in range(41)]
    def n(t):
        return sum((ts >= t and tw < ts) if hr else (ts < t) for hr, ts, tw in tops)
    best = max(n(t) for t in grid)
    run = [t for t in grid if n(t) == best]
    # the longest contiguous run of best values
    runs, cur = [], [run[0]]
    for t in run[1:]:
        if round(t - cur[-1], 2) == 0.01:
            cur.append(t)
        else:
            runs.append(cur); cur = [t]
    runs.append(cur)
    r = max(runs, key=len)
    return r[len(r) // 2], best


def summarise(ms):
    a = [m for m in ms if "n_right" in m]
    z = [m for m in ms if "n_right" not in m]
    rr = [1.0 / m["rank"] if m["rank"] else 0.0 for m in a]
    out = {"cues_with_right": len(a), "cues_without": len(z)}
    if a:
        out.update({"mrr": float(np.mean(rr)), "first@1": float(np.mean([m["rank"] == 1 for m in a])),
                    "first@5": float(np.mean([bool(m["rank"]) and m["rank"] <= 5 for m in a])),
                    "first@10": float(np.mean([bool(m["rank"]) and m["rank"] <= 10 for m in a])),
                    "right_in_top5": sum(m["top5"] for m in a), "right_in_top10": sum(m["top10"] for m in a),
                    "right_total": sum(m["n_right"] for m in a),
                    "margin_best_median": float(np.median([m["margin_best"] for m in a])),
                    "margin_best_positive": int(sum(m["margin_best"] > 0 for m in a)),
                    "margin_low_median": float(np.median([m["margin_low"] for m in a])),
                    "margin_low_positive": int(sum(m["margin_low"] > 0 for m in a)),
                    "seed_right": sum(m["right_over_floor"] for m in a), "seed_wrong": sum(m["wrong_over_floor"] for m in a)})
    if z:
        out.update({"none_clear": int(sum(m["over_floor"] == 0 for m in z)),
                    "none_mean_over": float(np.mean([m["over_floor"] for m in z])),
                    "none_max_over": int(max(m["over_floor"] for m in z)),
                    "none_top_median": float(np.median([m["top_score"] for m in z])),
                    "none_clear_at_label_floor": int(sum(m["over_label_floor"] == 0 for m in z))})
    return out


# ---------------------------------------------------------------- records
class View:
    def __init__(self, name, P, facts, pairs):
        hid = set(P["hides"].get(name, ()))
        rows = [r for r in facts if (r["source"] == "base" and r["tile"] not in hid) or r["source"] == name]
        self.name = name
        self.records = sorted({r["record"] for r in rows})
        self.model = {r["record"]: r["model"] for r in rows}
        self.rname = {r["record"]: r["record_name"] for r in rows}
        self.holds = collections.defaultdict(set)          # record -> pair ids (concept and short-string)
        self.links = collections.defaultdict(set)
        for r in rows:
            pid = f"{r['model']}.{r['field']}={r['shown']}"
            if r["kind"] == "concept" or r.get("kind2") == "string-pair":
                self.holds[r["record"]].add(pid)
            elif r["kind"] == "link":
                self.links[r["record"]].add(r["value"]); self.links[r["value"]].add(r["record"])
        self.per_model = collections.Counter(self.model.values())
        self.filled = collections.Counter((r["model"], r["field"]) for r in {(r["record"], r["model"], r["field"]): r for r in rows}.values())
        self.layer_records = {r["record"] for r in rows if r["source"] == name}

    def named(self, spec):
        if re.fullmatch(r"[0-9a-f]{8}", spec):
            return {r for r in self.records if r.startswith(spec)}
        return {r for r in self.layer_records if spec.lower() in (self.rname[r] or "").lower()
                and self.model[r] in ("NPC", "Place", "Relic", "PC", "Group", "Item Type")}


def record_scores(view, pairs, ids, s, floor, M, q, allowed):
    """-> {scoring: {record: score}} over records holding an allowed pair that clears the floor."""
    ix = {p: i for i, p in enumerate(ids)}
    N = len(view.records)
    df = collections.Counter(p for r in view.records for p in view.holds[r] if p in allowed)
    out = {"best": {}, "idf": {}, "idf+fill": {}, "mean": {}}
    for r in view.records:
        mine = [p for p in view.holds[r] if p in allowed]
        if not mine:
            continue
        over = [p for p in mine if s[ix[p]] >= floor]
        if over:
            out["best"][r] = max(s[ix[p]] for p in over)
            out["idf"][r] = sum(s[ix[p]] * math.log(1 + N / df[p]) for p in over)
            out["idf+fill"][r] = sum(s[ix[p]] * math.log(1 + N / df[p])
                                     * (1.1 - view.filled[(pairs[p]["model"], pairs[p]["field"])] / view.per_model[pairs[p]["model"]]) for p in over)
        c = float(unit(np.mean([M[ix[p]] for p in mine], axis=0)) @ q)
        if c >= floor:
            out["mean"][r] = c
    return out


def record_metrics(sc, expected, neutral):
    ranked = sorted((r for r in sc if r not in neutral), key=lambda r: (-sc[r], r in expected))
    rk = [n + 1 for n, r in enumerate(ranked) if r in expected]
    return {"n_right": len(expected), "returned": len(ranked), "right_returned": len(rk),
            "rank": rk[0] if rk else None, "top5": sum(x <= 5 for x in rk), "top10": sum(x <= 10 for x in rk)}


def rec_summary(ms):
    if not ms:
        return {}
    k5 = sum(min(5, m["n_right"]) for m in ms); k10 = sum(min(10, m["n_right"]) for m in ms)
    return {"cues": len(ms), "mrr": float(np.mean([1.0 / m["rank"] if m["rank"] else 0.0 for m in ms])),
            "first@1": int(sum(m["rank"] == 1 for m in ms)), "first@5": int(sum(bool(m["rank"]) and m["rank"] <= 5 for m in ms)),
            "top5": "%d/%d" % (sum(m["top5"] for m in ms), k5), "top10": "%d/%d" % (sum(m["top10"] for m in ms), k10),
            "recall": "%d/%d" % (sum(m["right_returned"] for m in ms), sum(m["n_right"] for m in ms)),
            "precision": "%d/%d" % (sum(m["right_returned"] for m in ms), sum(m["returned"] for m in ms))}


# ---------------------------------------------------------------- the run
def cmd_eval():
    P, facts, pairs = load()
    V = vectors()
    sets = {"declared": sorted(p for p in pairs if pairs[p]["declared"]),
            "used": sorted(p for p in pairs if pairs[p]["declared"] and pairs[p]["used"]),
            "extension": sorted(pairs)}
    res = {"sets": {k: len(v) for k, v in sets.items()}, "pair": {}, "floors": {}, "record": {}, "per_cue": {}}
    lines = []
    say = lambda *a: lines.append(" ".join(str(x) for x in a))
    for c in CUES:
        for p in c["pairs"] + c["ok"]:
            assert p in pairs and pairs[p]["declared"], (c["id"], p)
        for p in c["ext"]:
            assert p in pairs, (c["id"], p)
    views = {v: View(v, P, facts, pairs) for v in ["base"] + LAYERS}

    def right_of(c, setname):
        r = set(c["pairs"]) | (set(c["ext"]) if setname == "extension" else set())
        return r & set(sets[setname])

    for setname, ids in sets.items():
        F = forms(pairs, ids, V)
        methods = {}       # name -> (score, fixed floor or None, the matrix behind it)
        for name, M in F.items():
            methods[name] = (lambda c, M=M: M @ V[c["cue"]], None, M)
        methods["T0 at 0.74 (term vectors as today)"] = (methods["T0 value only"][0], LABEL_FLOOR, F["T0 value only"])
        methods["T1 phrase, instructed cue"] = (lambda c, M=F["T1 phrase"]: M @ V[PREFIX + c["cue"]], None, F["T1 phrase"])
        for base in ("T0 value only", "T1 phrase", "sum w=0.3"):      # post-hoc: best clause of the cue
            methods[base + ", cue in clauses"] = (lambda c, M=F[base]: np.max([M @ V[x] for x in clauses(c["cue"])], axis=0), None, F[base])
        methods["words (baseline)"] = (lambda c: word_scores(pairs, ids, c["cue"]), 0.5, F["T1 phrase"])
        methods["words, any value word (post-hoc)"] = (methods["words (baseline)"][0], 1e-9, F["T1 phrase"])
        res["pair"][setname] = {}; res["floors"][setname] = {}; res.setdefault("pair_at_0.74", {})[setname] = {}
        for name, (score, fixed, Mform) in methods.items():
            S = {c["id"]: score(c) for c in CUES}
            # the floor: chosen on half A
            if fixed is not None:
                floor, chosen = fixed, None
            else:
                tops = []
                for c in CUES:
                    if c["half"] == "A":
                        m = pair_metrics(ids, S[c["id"]], right_of(c, setname), set(c["ok"]), 0.0)
                        tops.append(("n_right" in m, m["top_score"], m["top_wrong"]))
                floor, nbest = choose_floor(tops)
                chosen = {"floor": floor, "handled_A": nbest, "of_A": len(tops)}
            per = {}
            for fl_name, fl in (("chosen", floor), ("label", LABEL_FLOOR)):
                ms = {c["id"]: pair_metrics(ids, S[c["id"]], right_of(c, setname), set(c["ok"]), fl) for c in CUES}
                per[fl_name] = ms
                for half in "AB":
                    h = [handled(ms[c["id"]], fl) for c in CUES if c["half"] == half]
                    res["floors"][setname].setdefault(name, {})["%s %s" % (fl_name, half)] = "%d/%d" % (sum(h), len(h))
            if chosen:
                res["floors"][setname][name].update(chosen)
            if name.startswith("words"):
                res["floors"][setname][name] = {k: v for k, v in res["floors"][setname][name].items() if k.startswith("chosen")}
            else:
                res["pair_at_0.74"][setname][name] = summarise(list(per["label"].values()))
            ms = per["chosen"]
            summ = {"all": summarise(list(ms.values()))}
            for k in "PCLSN":
                summ[k] = summarise([ms[c["id"]] for c in CUES if c["class"] == k])
            summ["B"] = summarise([ms[c["id"]] for c in CUES if c["half"] == "B"])
            summ["floor"] = floor
            res["pair"][setname][name] = summ
            res["per_cue"].setdefault(setname, {})[name] = ms

            # records, on each cue's view
            if setname == "used":
                continue
            allowed = set(ids)
            rec = collections.defaultdict(list)
            hop = []
            for c in CUES:
                view = views[c["view"]]
                right = right_of(c, setname)
                if c["records"] == "all":
                    exp = {r for r in view.records if right and right <= view.holds[r]}
                else:
                    exp = {r for r in view.records if view.holds[r] & right}
                okp = set(c["ok"])
                neutral = {r for r in view.records if r not in exp and view.holds[r] & okp and not (c["records"] == "all")}
                M = Mform
                q = V[PREFIX + c["cue"]] if "instructed" in name else V[c["cue"]]
                sc = record_scores(view, pairs, ids, S[c["id"]], floor, M, q, allowed)
                if name.startswith("words"):
                    sc.pop("mean")
                elif exp:        # post-hoc: ranking alone, no floor
                    for how, d in record_scores(view, pairs, ids, S[c["id"]], -1.0, M, q, allowed).items():
                        m = record_metrics(d, exp, neutral)
                        m["id"] = c["id"]
                        rec[how + " [no floor]"].append(m)
                for how, d in sc.items():
                    if exp:
                        m = record_metrics(d, exp, neutral)
                        m["id"] = c["id"]
                        rec[how].append(m)
                    elif not c["pairs"] and not (setname == "extension" and c["ext"]):
                        rec[how + " (no answer: records returned)"].append(len(d))
                # one hop from the five best records ("best" scoring)
                if c["named"]:
                    d = sc["best"]
                    seeds = sorted(d, key=lambda r: -d[r])[:5]
                    reach = set(seeds)
                    for r in seeds:
                        reach |= view.links[r]
                    want = [view.named(n) for n in c["named"]]
                    hop.append({"id": c["id"], "named": len(want), "in_seeds": sum(bool(w & set(seeds)) for w in want),
                                "after_hop": sum(bool(w & reach) for w in want), "hop_size": len(reach), "returned": len(d),
                                "resolved": sum(bool(w) for w in want)})
            out = {how: (rec_summary(v) if not how.endswith(")") else {"cues": len(v), "none": sum(x == 0 for x in v), "mean": float(np.mean(v)), "max": max(v)})
                   for how, v in rec.items()}
            out["per_cue"] = {how: v for how, v in rec.items() if not how.endswith(")")}
            out["hop"] = hop
            res["record"].setdefault(setname, {})[name] = out

    # term vectors as today: the field resolved separately
    tv = []
    for c in CUES:
        q = V[c["cue"]]
        for p in c["pairs"]:
            tv.append({"cue": c["id"], "pair": p, "concept": float(q8(V[pairs[p]["T0"]]) @ q),
                       "field": float(q8(V[pairs[p]["A"]]) @ q), "model": float(q8(V[pairs[p]["model"]]) @ q)})
    res["term_vectors_field_resolution"] = {
        "right pairs": len(tv), "concept >= 0.74": sum(t["concept"] >= LABEL_FLOOR for t in tv),
        "field alias >= 0.74": sum(t["field"] >= LABEL_FLOOR for t in tv), "model name >= 0.74": sum(t["model"] >= LABEL_FLOOR for t in tv),
        "concept and (field or model) >= 0.74": sum(t["concept"] >= LABEL_FLOOR and max(t["field"], t["model"]) >= LABEL_FLOOR for t in tv),
        "median concept cosine": float(np.median([t["concept"] for t in tv])), "median field cosine": float(np.median([t["field"] for t in tv]))}

    # separation
    ids = sets["declared"]
    F = forms(pairs, ids, V)
    ix = {p: i for i, p in enumerate(ids)}
    by_label = collections.defaultdict(list); by_field = collections.defaultdict(list)
    for p in ids:
        by_label[pairs[p]["label"].lower()].append(p); by_field[(pairs[p]["model"], pairs[p]["field"])].append(p)
    sep = {}
    for name, M in F.items():
        G = M @ M.T
        same_value = [G[ix[a], ix[b]] for v in by_label.values() for i, a in enumerate(v) for b in v[i + 1:]]
        same_field = [G[ix[a], ix[b]] for v in by_field.values() for i, a in enumerate(v) for b in v[i + 1:]]
        iu = np.triu_indices(len(ids), 1)
        mp = []
        for cue, right, foil in MINIMAL:
            q = V[cue]
            mp.append(float(M[ix[right]] @ q - M[ix[foil]] @ q))
        sep[name] = {"same value, other field (n=%d)" % len(same_value): [float(np.min(same_value)), float(np.median(same_value)), float(np.max(same_value))],
                     "same field, other value (n=%d)" % len(same_field): [float(np.min(same_field)), float(np.median(same_field)), float(np.max(same_field))],
                     "any two pairs": [float(np.min(G[iu])), float(np.median(G[iu])), float(np.max(G[iu]))],
                     "minimal cues right of %d" % len(MINIMAL): int(sum(x > 0 for x in mp)), "minimal margins": [round(x, 3) for x in mp],
                     "minimal median margin": float(np.median(mp))}
    res["separation"] = sep

    # link pairs, as phrases (a look, not a measurement)
    LP = link_pairs(facts)
    LM = np.stack([q8(V[s]) for s in LP])
    res["link_probe"] = {}
    for c in CUES:
        if c["id"] in LINK_PROBE:
            s = LM @ V[c["cue"]]
            top = np.argsort(-s)[:5]
            res["link_probe"][c["id"] + " " + c["cue"][:60]] = [(LP[i], round(float(s[i]), 3)) for i in top]
    res["link_pairs_distinct (base + cap-wren)"] = len(LP)

    # bytes: the pair vectors in the layout of terms_vectors.parquet
    import pyarrow as pa, pyarrow.parquet as pq
    def size(idlist, form="T1"):
        rows = sorted({key(pairs[p][form]): np.round(V[pairs[p][form]] * 127).astype(np.int8) for p in idlist}.items())
        t = pa.table({"channel": ["label"] * len(rows), "key": [k for k, _ in rows],
                      "vec": pa.array([v.tolist() for _, v in rows], type=pa.list_(pa.int8()))})
        path = os.path.join(OUT, "pair_vectors_%d.parquet" % len(rows))
        pq.write_table(t, path, compression="zstd")
        return {"vectors": len(rows), "bytes": os.path.getsize(path)}
    head_bytes = sum(os.path.getsize(f) for f in glob.glob(os.path.join(HEAD, "*")))
    res["bytes"] = {"used in the base": size([p for p in sets["used"] if any(r["source"] == "base" and f"{r['model']}.{r['field']}={r['shown']}" == p for r in facts)]),
                    "used, base and layers": size(sets["used"]), "declared": size(sets["declared"]),
                    "head": head_bytes, "head terms_vectors.parquet": os.path.getsize(os.path.join(HEAD, "terms_vectors.parquet")),
                    "head concepts_*.parquet": sum(os.path.getsize(f) for f in glob.glob(os.path.join(HEAD, "concepts_*.parquet")))}

    # reach
    reach = {}
    for src in ["base"] + LAYERS:
        c = collections.Counter()
        for r in facts:
            if r["source"] != src:
                continue
            if r["kind"] == "concept":
                c["concept"] += 1
            elif r["kind"] == "link":
                c["link"] += 1
            elif r["datatype"] == "string":
                short = len(str(r["shown"])) <= 24 and len(str(r["shown"]).split()) <= 3
                c["name field" if r["field"] == "name" else ("short string" if short else "prose")] += 1
            else:
                c[{"edtf": "date", "number": "number", "boolean": "boolean"}.get(r["datatype"], r["datatype"])] += 1
        if src != "base":
            made, notes, chars = {}, set(), 0
            for l in open(os.path.join(OUT, "layers", src, "journal.jsonl")):
                d = json.loads(l)
                if d["op"] == "fact":
                    if d["header"].get("created"):
                        made[d["resource_id"]] = d["header"].get("name") or ""
                        if d["header"].get("description"):
                            c["descriptor description of a made record"] += 0
                    if d.get("note"):
                        notes.add((d["tile_id"]))
            c["name of a record the player made"] = len(made)
            c["notes on facts"] = len(notes)
        reach[src] = dict(c)
    share = {}
    tot = collections.Counter()
    for src in LAYERS:
        c = reach[src]
        lit = sum(c.get(k, 0) for k in ("date", "number", "boolean", "short string", "prose", "name field"))
        vals = c.get("concept", 0) + c.get("link", 0) + lit
        v = views[src]
        with_concept = {r for r in v.layer_records if any(f["source"] == src and f["record"] == r and f["kind"] == "concept" for f in facts)}
        any_concept = {r for r in v.records if any(pairs[p]["kind"] == "concept" for p in v.holds[r])}
        hop_layer = set(with_concept); hop_any = set(any_concept)
        for r in with_concept:
            hop_layer |= v.links[r]
        for r in any_concept:
            hop_any |= v.links[r]
        share[src] = {"values": vals, "concept": c.get("concept", 0), "link": c.get("link", 0), "literal": lit,
                      "short string": c.get("short string", 0), "made names": c["name of a record the player made"],
                      "records touched": len(v.layer_records), "touched records holding a remembered concept": len(with_concept),
                      "touched records within one link of one of those": len(hop_layer & v.layer_records),
                      "touched records holding any concept (base or remembered)": len(any_concept & v.layer_records),
                      "touched records within one link of any record holding a concept": len(hop_any & v.layer_records)}
        tot.update(share[src])
    share["all six"] = dict(tot)
    res["reach"] = reach; res["reach_share"] = share
    json.dump(res, open(os.path.join(OUT, "results.json"), "w"), indent=1, ensure_ascii=False, default=str)

    # ---- the report
    for setname in sets:
        say("\n## pair level, candidate set '%s' (%d pairs), floor chosen on half A" % (setname, len(sets[setname])))
        say("%-36s %5s | %5s %5s %5s %5s | %7s %7s | %9s %9s | %s | %s" % (
            "form", "floor", "MRR", "@1", "@5", "@10", "top5", "top10", "margin>0", "med.marg", "seeds right/wrong", "no-answer: none clear, mean over, max, median top"))
        for name, s in res["pair"][setname].items():
            a = s["all"]
            say("%-36s %5.2f | %5.2f %5.2f %5.2f %5.2f | %3d/%-3d %3d/%-3d | %4d/%-4d %9.3f | %4d/%d wrong %d | %d/%d, %.1f, %d, %.2f" % (
                name, s["floor"], a["mrr"], a["first@1"], a["first@5"], a["first@10"], a["right_in_top5"], a["right_total"],
                a["right_in_top10"], a["right_total"], a["margin_best_positive"], a["cues_with_right"], a["margin_best_median"],
                a["seed_right"], a["right_total"], a["seed_wrong"],
                a["none_clear"], a["cues_without"], a["none_mean_over"], a["none_max_over"], a["none_top_median"]))
        say("  by class (MRR, first right at 1):")
        for name, s in res["pair"][setname].items():
            say("  %-36s " % name + "  ".join("%s %.2f/%.2f" % (k, s[k]["mrr"], s[k]["first@1"]) for k in "PCLS" if "mrr" in s[k])
                + "  | lowest-right margin > 0: %d/%d, median %.3f" % (s["all"]["margin_low_positive"], s["all"]["cues_with_right"], s["all"]["margin_low_median"]))
        say("  floors (cues handled; chosen on A, tested on B; and the label floor 0.74):")
        for name, f in res["floors"][setname].items():
            say("  %-36s %s" % (name, json.dumps(f)))
    for setname in res["record"]:
        say("\n## record level, candidate set '%s'" % setname)
        for name, o in res["record"][setname].items():
            for how, s in o.items():
                if how in ("per_cue", "hop"):
                    continue
                say("%-36s %-40s %s" % (name, how, json.dumps(s)))
            h = o["hop"]
            say("%-36s %-40s named %d (resolved %d): in the 5 seeds %d, after one hop %d; median hop size %d" % (
                name, "links", sum(x["named"] for x in h), sum(x["resolved"] for x in h), sum(x["in_seeds"] for x in h),
                sum(x["after_hop"] for x in h), int(np.median([x["hop_size"] for x in h]))))
    say("\n## term vectors as today, field resolution\n" + json.dumps(res["term_vectors_field_resolution"], indent=1))
    say("\n## separation (min, median, max cosine)")
    for name, s in sep.items():
        say(name, json.dumps(s))
    say("\n## link probe\n" + json.dumps(res["link_probe"], indent=1, ensure_ascii=False))
    say("\n## bytes\n" + json.dumps(res["bytes"], indent=1))
    say("\n## reach\n" + json.dumps(reach))
    say("\n## reach, shares")
    for k, v in share.items():
        say(k, json.dumps(v), "| concept %.1f%% link %.1f%% literal %.1f%% of values; concept %.1f%% of values and made names" % (
            100 * v["concept"] / v["values"], 100 * v["link"] / v["values"], 100 * v["literal"] / v["values"],
            100 * v["concept"] / (v["values"] + v["made names"])))
    say("\n## pair level at the label floor 0.74, declared set")
    for name, a in res["pair_at_0.74"]["declared"].items():
        say("%-36s seeds right %d/%d wrong %d | no-answer: none clear %d/%d, mean over %.1f" % (
            name, a["seed_right"], a["right_total"], a["seed_wrong"], a["none_clear_at_label_floor"], a["cues_without"], a["none_mean_over"]))
    say("\n## per cue, declared set, T1 phrase (chosen floor)")
    ms = res["per_cue"]["declared"]["T1 phrase"]
    for c in CUES:
        m = ms[c["id"]]
        say("%s %s rank %s top5 %s/%s best_right %s top_wrong %.3f top=%s %.3f over %d | %s" % (
            c["id"], c["half"], m.get("rank", "-"), m.get("top5", "-"), m.get("n_right", "-"),
            ("%.3f" % m["best_right"]) if "best_right" in m else "-", m["top_wrong"], m["top"], m["top_score"], m["over_floor"], c["cue"][:50]))
    open(os.path.join(OUT, "report.txt"), "w").write("\n".join(lines) + "\n")
    print("\n".join(lines))


if __name__ == "__main__":
    {"embed": cmd_embed, "eval": cmd_eval}.get(sys.argv[1] if len(sys.argv) > 1 else "", lambda: print(__doc__))()
