#!/usr/bin/env python3
"""Score the typing probe. See PROTOCOL.md for every definition used here.

Usage: python3 analyze.py [RUN_DIR] > tables.md
RUN_DIR defaults to $TYPING_RUN_DIR, else ../../../../rm-bench-data/memory-probes/typing/run
(relative to this file). It holds <pid>/answer.json for each participant of
participants.json. Also writes RUN_DIR/../results.json.
"""
import csv, itertools, json, os, random, re, sys
from collections import Counter, defaultdict

here = os.path.dirname(os.path.abspath(__file__))
RUN = (sys.argv[1] if len(sys.argv) > 1 else os.environ.get("TYPING_RUN_DIR")
       or os.path.join(here, "..", "..", "..", "..", "rm-bench-data", "memory-probes", "typing", "run"))
ONT = json.load(open(os.path.join(here, "ontology.json")))
FACTS = json.load(open(os.path.join(here, "facts.json")))["facts"]
PARTS = json.load(open(os.path.join(here, "participants.json")))["participants"]
C, P = ONT["classes"], ONT["properties"]
ROOT = "E1_CRM_Entity"
CODE = re.compile(r"^([A-Z]+\d+[a-z]*)")
CODE_OF = {CODE.match(k).group(1): k for k in list(C) + list(P)}
PRIMITIVE = {"E62": "lit:text", "E60": "lit:number", "E61": "lit:date", "E59": "lit:text",
             "E94": "lit:text", "E95": "lit:text"}
LITERALS = {"text", "number", "date", "term"}
LEVELS = ["raw", 0, 1, 2, "any"]
PROJ = {"p": (1,), "sp": (0, 1), "spo": (0, 1, 2)}

# ---------------------------------------------------------------- ontology


def norm(s):
    return re.sub(r"[^a-z0-9]", "", s.lower())


def resolve(s, flags, what):
    """Identifier as written -> official identifier, by its code. Unknown
    codes are kept as an opaque token (they can still agree with themselves)."""
    s = (s or "").strip()
    if s.startswith("cairn:"):
        flags.append("schema_local_property")
        return s
    t = re.sub(r"^[a-z]+:", "", s)
    m = re.match(r"^([EIJPS]\d+[a-z]*)(?:[_\s]+(.*))?$", t)
    if not m or m.group(1) not in CODE_OF:
        flags.append("unknown_" + what)
        return "?" + s
    off = CODE_OF[m.group(1)]
    if (off in C) != (what == "class"):
        flags.append("unknown_" + what)
        return "?" + s
    if norm(t) != norm(off):
        flags.append("label_mismatch_" + what)
    return off


def ancestors(x, table, memo={}):
    """{ancestor: shortest distance}, reflexive."""
    if (id(table), x) in memo:
        return memo[(id(table), x)]
    out = {x: 0}
    frontier = [x]
    while frontier:
        nxt = []
        for a in frontier:
            for par in (table.get(a) or {}).get("parents", []):
                if par not in out:
                    out[par] = out[a] + 1
                    nxt.append(par)
        frontier = nxt
    memo[(id(table), x)] = out
    return out


def is_sub(a, b, table):
    return b in ancestors(a, table)


def agree(a, b, level, table):
    if a == b:
        return True
    if level in ("raw", 0) or a.startswith(("lit:", "?", "cairn:")) or b.startswith(("lit:", "?", "cairn:")):
        return False
    A, B = ancestors(a, table), ancestors(b, table)
    for c in A:
        if c in B and not (table is C and c == ROOT):
            if level == "any" or (A[c] <= level and B[c] <= level):
                return True
    return False


def t_agree(x, y, level, proj):
    for i in PROJ[proj]:
        if not agree(x[i], y[i], level, P if i == 1 else C):
            return False
    return True

# ---------------------------------------------------------------- answers


FIELDS = {}
for r in csv.DictReader(open(os.path.join(here, "cairn_fields.csv"), newline="")):
    FIELDS[(norm(r["model"]), r["field"].lower())] = r
MODEL_CLASS = {norm(r["model"]): r["model_class"] for r in FIELDS.values()}


def obj_token(o, flags):
    if not isinstance(o, dict):
        flags.append("bad_object")
        return "?"
    if o.get("literal"):
        k = str(o["literal"]).strip().lower()
        if k not in LITERALS:
            flags.append("bad_literal_kind")
        if k == "term":
            flags.append("term_literal")
            return "E55_Type"
        return "lit:" + k
    raw = re.sub(r"^[a-z]+:", "", str(o.get("class") or "").strip())
    m = re.match(r"^E(59|60|61|62|94|95)(_|$)", raw)
    if m:
        flags.append("primitive_class_named")
        return PRIMITIVE["E" + m.group(1)]
    return resolve(o.get("class"), flags, "class")


def field_triple(model, field, flags):
    f = FIELDS.get((norm(model or ""), (field or "").split(".")[-1].strip().lower()))
    if not f:
        flags.append("unknown_field")
        return None, None
    s = f["model_class"]
    if f["inside_field"]:
        s = FIELDS[(norm(model), f["inside_field"])]["class"]
    fl = []
    p = resolve(f["property"], fl, "property")
    o = obj_token({"class": f["class"]}, fl)
    return (s, p, o), f["model"] + "." + f["field"]


def canonical(t, flags):
    s, p, o = t
    if p in P and re.match(r"^[A-Z]+\d+i", p) and P[p]["inverse"] and not o.startswith("lit:"):
        return (o, P[p]["inverse"], s)
    return t


def validity(t, flags):
    s, p, o = t
    if p not in P:
        return
    d, r = P[p]["domain"], P[p]["range"]
    if s in C and d and not is_sub(s, d, C):
        flags.append("domain_violation")
    if r == "rdfs:Literal":
        if not o.startswith("lit:") and "term_literal" not in flags:
            flags.append("range_violation_entity_for_literal")
    elif r:
        if o.startswith("lit:"):
            flags.append("literal_for_entity")
        elif o in C and not is_sub(o, r, C):
            flags.append("range_violation")


def load(part):
    """-> (facts: {fid: [statement]}, problems: [str])"""
    path = os.path.join(RUN, part["pid"], "answer.json")
    problems = []
    if not os.path.exists(path):
        return {}, ["no answer file"]
    raw = open(path, encoding="utf-8").read()
    try:
        data = json.loads(raw)
    except Exception:
        a, b = raw.find("{"), raw.rfind("}")
        try:
            data = json.loads(raw[a:b + 1])
            problems.append("repaired: text outside the outermost braces stripped")
        except Exception as e:
            return {}, [f"malformed JSON: {e}"]
    out = {}
    for f in data.get("facts", []) if isinstance(data, dict) else []:
        sts = []
        for st in f.get("statements", []) or []:
            flags = []
            field = None
            use = None
            if part["cond"] == 3:
                use = st.get("use")
                if use == "existing":
                    t, field = field_triple(st.get("model"), st.get("field"), flags)
                    if t is None:
                        t = ("?", "?" + str(st.get("model")) + "." + str(st.get("field")), "?")
                else:
                    use = "new"
                    mc = st.get("model_class") or MODEL_CLASS.get(norm(st.get("model") or ""))
                    s = resolve(mc, flags, "class")
                    t = (s, resolve(st.get("property"), flags, "property"), obj_token(st.get("object"), flags))
                    validity(t, flags)
            else:
                sub = st.get("subject") or {}
                t = (resolve(sub.get("class") if isinstance(sub, dict) else None, flags, "class"),
                     resolve(st.get("property"), flags, "property"), obj_token(st.get("object"), flags))
                validity(t, flags)
            sts.append({"raw": t, "t": canonical(t, flags), "core": bool(st.get("core")),
                        "flags": flags, "field": field, "use": use,
                        "model": st.get("model"), "name": st.get("field"), "as_written": st})
        out[f.get("id")] = sts
    return out, problems

# ---------------------------------------------------------------- metrics


def core_of(sts, problems=None):
    cores = [s for s in sts if s["core"]]
    if len(cores) == 1:
        return cores[0]
    if problems is not None and sts:
        problems.append("no core" if not cores else "several cores")
    return cores[0] if cores else (sts[0] if sts else None)


def proj(t, name):
    return tuple(t[i] for i in PROJ[name])


def pair_core(a, b, level, pj):
    ca, cb = core_of(a), core_of(b)
    if not ca or not cb:
        return 0.0
    k = "raw" if level == "raw" else "t"
    return float(t_agree(ca[k], cb[k], level, pj))


def pair_any(a, b, level, pj):
    k = "raw" if level == "raw" else "t"
    return float(any(t_agree(x[k], y[k], level, pj) for x in a for y in b))


def pair_jaccard(a, b, pj):
    A, B = {proj(x["t"], pj) for x in a}, {proj(x["t"], pj) for x in b}
    return len(A & B) / len(A | B) if A | B else 0.0


def mean(xs):
    xs = list(xs)
    return sum(xs) / len(xs) if xs else float("nan")


def boot(per_fact, n=2000, seed=7):
    rnd = random.Random(seed)
    v = list(per_fact)
    ms = sorted(mean(rnd.choice(v) for _ in v) for _ in range(n))
    return ms[int(0.025 * n)], ms[int(0.975 * n)]


def analyse(cond, parts, answers):
    pids = [p["pid"] for p in parts]
    model = {p["pid"]: p["model"] for p in parts}
    pairs = list(itertools.combinations(pids, 2))
    res = {"n": len(pids), "pairs": len(pairs), "facts": {}}
    for f in FACTS:
        fid = f["id"]
        S = {p: answers[p].get(fid, []) for p in pids}
        R = {"coverage": f["coverage"], "n_statements": {p: len(S[p]) for p in pids}}
        for rule in ("core", "any"):
            for pj in PROJ:
                for lv in LEVELS:
                    fn = pair_core if rule == "core" else pair_any
                    R[f"{rule}|{pj}|{lv}"] = mean(fn(S[a], S[b], lv, pj) for a, b in pairs)
        for pj in PROJ:
            R[f"jaccard|{pj}|0"] = mean(pair_jaccard(S[a], S[b], pj) for a, b in pairs)
        for grp, test in (("within", lambda a, b: model[a] == model[b]), ("cross", lambda a, b: model[a] != model[b])):
            sel = [(a, b) for a, b in pairs if test(a, b)]
            for pj in ("p", "spo"):
                R[f"{grp}|core|{pj}|0"] = mean(pair_core(S[a], S[b], 0, pj) for a, b in sel)
        # plurality share, core rule
        for pj in PROJ:
            for k in ("raw", "t"):
                cnt = Counter(proj(core_of(S[p])[k], pj) for p in pids if core_of(S[p]))
                R[f"plurality|{pj}|{'raw' if k == 'raw' else 0}"] = (max(cnt.values()) if cnt else 0) / len(pids)
        # practical test: the (subject class, property) query of the modal core typing
        def retrieved(q, sub):
            n = 0
            for p in pids:
                for x in S[p]:
                    s_, p_ = x["t"][0], x["t"][1]
                    if q[0] is None:
                        ok = (p_ == q[1]) or (sub and p_ in P and q[1] in P and is_sub(p_, q[1], P))
                    else:
                        ok = (s_ == q[0] and p_ == q[1]) or (
                            sub and s_ in C and q[0] in C and p_ in P and q[1] in P
                            and is_sub(s_, q[0], C) and is_sub(p_, q[1], P))
                    if ok:
                        n += 1
                        break
            return n
        cores = [core_of(S[p])["t"] for p in pids if core_of(S[p])]
        cnt = Counter((t[0], t[1]) for t in cores)
        if cnt:
            q = sorted(cnt, key=lambda q: (-cnt[q], -retrieved(q, False), q))[0]
            R["query"] = {"sp": list(q), "core_exact": cnt[q], "any_exact": retrieved(q, False),
                          "any_subsumed": retrieved(q, True)}
            cp = Counter(t[1] for t in cores)
            qp = sorted(cp, key=lambda p_: (-cp[p_], -retrieved((None, p_), False), p_))[0]
            R["query_p"] = {"p": qp, "core_exact": cp[qp], "any_exact": retrieved((None, qp), False),
                            "any_subsumed": retrieved((None, qp), True)}
            allsp = Counter()
            for p in pids:
                for sp in {(x["t"][0], x["t"][1]) for x in S[p]}:
                    allsp[sp] += 1
            best = sorted(allsp, key=lambda q: (-allsp[q], q))[0]
            R["best_any_query"] = {"sp": list(best), "any_exact": allsp[best]}
        else:
            R["query"] = {"sp": None, "core_exact": 0, "any_exact": 0, "any_subsumed": 0}
            R["query_p"] = {"p": None, "core_exact": 0, "any_exact": 0, "any_subsumed": 0}
            R["best_any_query"] = {"sp": None, "any_exact": 0}
        # the Cairn field typing as reference
        refs = []
        for rf in f["reference_fields"]:
            t, _ = field_triple(*rf.split("."), [])
            refs.append(canonical(t, []))
        if refs:
            for lv in (0, 2):
                R[f"ref_hit|{lv}"] = mean(float(any(t_agree(x["t"], r, lv, "sp") for x in S[p] for r in refs)) for p in pids)
                R[f"ref_core_hit|{lv}"] = mean(float(bool(core_of(S[p])) and any(t_agree(core_of(S[p])["t"], r, lv, "sp") for r in refs)) for p in pids)
        if cond == 3:
            R["core_existing"] = mean(float(bool(core_of(S[p])) and core_of(S[p])["use"] == "existing") for p in pids)
            R["core_field"] = {p: (core_of(S[p])["field"] or "NEW:" + str(core_of(S[p])["model"]) + "." + str(core_of(S[p])["name"])) if core_of(S[p]) else None for p in pids}
            cf = [R["core_field"][p] for p in pids]
            R["core_same_existing_field"] = mean(float(a is not None and a == b and not a.startswith("NEW:")) for a, b in itertools.combinations(cf, 2))
            if f["reference_fields"]:
                used = {p: {x["field"] for x in S[p] if x["field"]} for p in pids}
                R["ref_field_any"] = mean(float(bool(used[p] & set(f["reference_fields"]))) for p in pids)
                R["ref_field_all"] = mean(float(set(f["reference_fields"]) <= used[p]) for p in pids)
                R["ref_field_core"] = mean(float(R["core_field"][p] in f["reference_fields"]) for p in pids)
            R["new_fields"] = {p: [f"{x['model']}.{x['name']} = {x['t'][0]} {x['t'][1]} {x['t'][2]}" for x in S[p] if x["use"] == "new"] for p in pids}
        R["cores"] = {p: (" ".join(core_of(S[p])["raw"]) if core_of(S[p]) else None) for p in pids}
        res["facts"][fid] = R
    return res


def main():
    answers, problems = {}, {}
    for p in PARTS:
        answers[p["pid"]], problems[p["pid"]] = load(p)
    out = {"participants": PARTS, "problems": problems, "conditions": {}, "validity": {}, "decomposition": {}}
    md = []
    fids = [f["id"] for f in FACTS]
    cov = {f["id"]: f["coverage"] for f in FACTS}
    groups = [("all", fids)] + [(c, [f for f in fids if cov[f] == c]) for c in ("field", "part", "none")]

    for cond in (1, 2, 3):
        parts = [p for p in PARTS if p["cond"] == cond]
        for p in parts:
            miss = [f for f in fids if not answers[p["pid"]].get(f)]
            if miss:
                problems[p["pid"]].append("facts with no statement: " + ",".join(miss))
            nc = [f for f in fids if answers[p["pid"]].get(f) and sum(s["core"] for s in answers[p["pid"]][f]) != 1]
            if nc:
                problems[p["pid"]].append("facts without exactly one core: " + ",".join(nc))
        out["conditions"][cond] = analyse(cond, parts, answers)
        # validity
        V = {}
        for p in parts:
            for gname, gf in groups:
                c = Counter()
                for f in gf:
                    for s in answers[p["pid"]].get(f, []):
                        if cond == 3 and s["use"] == "existing":
                            c["existing_field_statements"] += 1
                            if "unknown_field" in s["flags"]:
                                c["unknown_field"] += 1
                            continue
                        c["typed_statements"] += 1
                        for fl in set(s["flags"]):
                            c[fl] += 1
                        if any(x.startswith("unknown_") for x in s["flags"]):
                            c["statements_with_unknown_identifier"] += 1
                        if any(x in ("domain_violation", "range_violation", "range_violation_entity_for_literal") for x in s["flags"]):
                            c["statements_with_domain_or_range_violation"] += 1
                V.setdefault(gname, {})[p["pid"]] = dict(c)
        out["validity"][cond] = V
        out["decomposition"][cond] = {p["pid"]: {g: mean(len(answers[p["pid"]].get(f, [])) for f in gf) for g, gf in groups} for p in parts}

    # ------------------------------------------------------------ tables
    def agg(cond, key, gf):
        return mean(out["conditions"][cond]["facts"][f][key] for f in gf if key in out["conditions"][cond]["facts"][f])

    def pct(x):
        return "n/a" if x != x else f"{100 * x:.0f}%"

    md.append("## Participants and problems\n")
    md.append("| participant | condition | model | problems |\n|---|---|---|---|")
    for p in PARTS:
        md.append(f"| {p['pid']} | {p['cond']} | {p['model']} | {'; '.join(problems[p['pid']]) or 'none'} |")

    md.append("\n## Pairwise agreement (mean over facts of the share of participant pairs that agree)\n")
    for gname, gf in groups:
        md.append(f"\n### Facts: {gname} (n = {len(gf)})\n")
        md.append("| measure | cond 1 memory | cond 2 closed list | cond 3 schema first |\n|---|---|---|---|")
        rows = [("core statement, property, as written", "core|p|raw"), ("core, property, inverse-normalised", "core|p|0"),
                ("core, property, lifted 1", "core|p|1"), ("core, property, lifted 2", "core|p|2"), ("core, property, any common ancestor", "core|p|any"),
                ("core, triple, as written", "core|spo|raw"), ("core, triple, inverse-normalised", "core|spo|0"),
                ("core, triple, lifted 1", "core|spo|1"), ("core, triple, lifted 2", "core|spo|2"), ("core, triple, any common ancestor below root", "core|spo|any"),
                ("core, subject class + property, inverse-normalised", "core|sp|0"),
                ("any-overlap, property, inverse-normalised", "any|p|0"), ("any-overlap, triple, inverse-normalised", "any|spo|0"),
                ("any-overlap, triple, lifted 2", "any|spo|2"),
                ("Jaccard of statement sets, property", "jaccard|p|0"), ("Jaccard of statement sets, triple", "jaccard|spo|0"),
                ("share held by most common core property (as written)", "plurality|p|raw"),
                ("share held by most common core property (inverse-normalised)", "plurality|p|0"),
                ("share held by most common core triple (as written)", "plurality|spo|raw"),
                ("share held by most common core triple (inverse-normalised)", "plurality|spo|0"),
                ("same-model pairs: core property", "within|core|p|0"), ("cross-model pairs: core property", "cross|core|p|0"),
                ("same-model pairs: core triple", "within|core|spo|0"), ("cross-model pairs: core triple", "cross|core|spo|0"),
                ("reference (Cairn field typing) matched by any statement, exact", "ref_hit|0"),
                ("reference matched by any statement, lifted 2", "ref_hit|2"),
                ("reference matched by the core statement, exact", "ref_core_hit|0")]
        for label, key in rows:
            md.append(f"| {label} | " + " | ".join(pct(agg(c, key, gf)) for c in (1, 2, 3)) + " |")
    md.append("\n### 95% bootstrap intervals over the 29 facts (2000 resamples)\n")
    md.append("| measure | cond 1 | cond 2 | cond 3 |\n|---|---|---|---|")
    for label, key in (("core property, inverse-normalised", "core|p|0"), ("core triple, inverse-normalised", "core|spo|0"), ("core triple, lifted 2", "core|spo|2"), ("any-overlap triple", "any|spo|0")):
        cells = []
        for c in (1, 2, 3):
            lo, hi = boot([out["conditions"][c]["facts"][f][key] for f in fids])
            cells.append(f"{pct(agg(c, key, fids))} ({pct(lo)} to {pct(hi)})")
        md.append(f"| {label} | " + " | ".join(cells) + " |")

    md.append("\n## The practical test: one (subject class, property) query per fact, from the most common core typing\n")
    md.append("| facts | figure | cond 1 | cond 2 | cond 3 |\n|---|---|---|---|---|")
    qsum = {}
    for gname, gf in groups:
        for label, qk, k in (("typings retrieved, core statement only, exact", "query", "core_exact"), ("typings retrieved, any statement, exact", "query", "any_exact"),
                             ("typings retrieved, any statement, with subsumption", "query", "any_subsumed"),
                             ("property-only query: any statement, exact", "query_p", "any_exact"), ("property-only query: with subsumption", "query_p", "any_subsumed"),
                             ("upper bound: the best (class, property) pair anywhere in the statements", "best_any_query", "any_exact")):
            cells = []
            for c in (1, 2, 3):
                n = out["conditions"][c]["n"]
                got = sum(out["conditions"][c]["facts"][f][qk][k] for f in gf)
                qsum[(gname, label, c)] = (got, n * len(gf))
                cells.append(f"{got} of {n * len(gf)} ({pct(got / (n * len(gf)))})")
            md.append(f"| {gname} ({len(gf)}) | {label} | " + " | ".join(cells) + " |")
        for label, thr in (("facts where the query retrieves every participant (with subsumption)", 0), ("facts where it retrieves all but one or better", 1)):
            cells = []
            for c in (1, 2, 3):
                n = out["conditions"][c]["n"]
                cells.append(f"{sum(1 for f in gf if out['conditions'][c]['facts'][f]['query']['any_subsumed'] >= n - thr)} of {len(gf)}")
            md.append(f"| {gname} ({len(gf)}) | {label} | " + " | ".join(cells) + " |")
    md.append("\n### Per fact: the query and how many participants it retrieves (core exact / any exact / any with subsumption)\n")
    md.append("| fact | coverage | cond 1 | cond 2 | cond 3 |\n|---|---|---|---|---|")
    for f in fids:
        cells = []
        for c in (1, 2, 3):
            q = out["conditions"][c]["facts"][f]["query"]
            n = out["conditions"][c]["n"]
            cells.append(f"`{' '.join(q['sp']) if q['sp'] else '-'}` {q['core_exact']}/{q['any_exact']}/{q['any_subsumed']} of {n}")
        md.append(f"| {f} | {cov[f]} | " + " | ".join(cells) + " |")

    md.append("\n## Validity (statements typed by the participant; in cond 3 only newly declared fields)\n")
    md.append("| participant | model | typed statements | with an identifier not in the ontology | label does not match code | domain or range violated | literal given where an entity is expected | primitive class named | existing-field statements (cond 3) | unknown field (cond 3) |\n|---|---|---|---|---|---|---|---|---|---|")
    for cond in (1, 2, 3):
        for p in [p for p in PARTS if p["cond"] == cond]:
            v = out["validity"][cond]["all"][p["pid"]]
            md.append(f"| {p['pid']} | {p['model']} | {v.get('typed_statements', 0)} | {v.get('statements_with_unknown_identifier', 0)} | {v.get('label_mismatch_class', 0) + v.get('label_mismatch_property', 0)} | {v.get('statements_with_domain_or_range_violation', 0)} | {v.get('literal_for_entity', 0)} | {v.get('primitive_class_named', 0)} | {v.get('existing_field_statements', 0)} | {v.get('unknown_field', 0)} |")
    md.append("\n### Validity by coverage, summed over participants\n")
    md.append("| cond | facts | typed statements | unknown identifier | domain or range violated | literal for entity |\n|---|---|---|---|---|---|")
    for cond in (1, 2, 3):
        for gname, gf in groups:
            tot = Counter()
            for v in out["validity"][cond][gname].values():
                tot.update(v)
            md.append(f"| {cond} | {gname} | {tot['typed_statements']} | {tot['statements_with_unknown_identifier']} | {tot['statements_with_domain_or_range_violation']} | {tot['literal_for_entity']} |")

    md.append("\n## Statements per fact (mean per participant)\n")
    md.append("| participant | model | all | field | part | none |\n|---|---|---|---|---|---|")
    for cond in (1, 2, 3):
        for p in [p for p in PARTS if p["cond"] == cond]:
            d = out["decomposition"][cond][p["pid"]]
            md.append(f"| {p['pid']} | {p['model']} | " + " | ".join(f"{d[g]:.1f}" for g in ("all", "field", "part", "none")) + " |")

    md.append("\n## Condition 3: use of the existing schema\n")
    md.append("| facts | figure | value |\n|---|---|---|")
    for gname, gf in groups:
        for label, key in (("core statement uses an existing field", "core_existing"), ("pairs whose core statement is the same existing field", "core_same_existing_field"),
                           ("participants using at least one of the reference fields", "ref_field_any"), ("participants using all the reference fields", "ref_field_all"),
                           ("participants whose core statement is a reference field", "ref_field_core")):
            md.append(f"| {gname} ({len(gf)}) | {label} | {pct(agg(3, key, gf))} |")

    md.append("\n## Where the alignment rule matters most (triple, inverse-normalised; pairwise share by rule)\n")
    md.append("| cond | fact | core rule | any-overlap | Jaccard | spread |\n|---|---|---|---|---|---|")
    sens = []
    for cond in (1, 2, 3):
        for f in fids:
            R = out["conditions"][cond]["facts"][f]
            v = (R["core|spo|0"], R["any|spo|0"], R["jaccard|spo|0"])
            sens.append((max(v) - min(v), cond, f, v))
    for sp, cond, f, v in sorted(sens, reverse=True)[:9]:
        md.append(f"| {cond} | {f} | {pct(v[0])} | {pct(v[1])} | {pct(v[2])} | {pct(sp)} |")

    md.append("\n## Per fact: core-statement agreement (pairwise, inverse-normalised) and the core typings as written\n")
    for cond in (1, 2, 3):
        md.append(f"\n### Condition {cond}\n")
        md.append("| fact | coverage | property | triple | triple lifted 2 | statements (min to max) | core typings as written (count) |\n|---|---|---|---|---|---|---|")
        for f in fids:
            R = out["conditions"][cond]["facts"][f]
            cnt = Counter(v for v in R["cores"].values() if v)
            ns = R["n_statements"].values()
            md.append(f"| {f} | {cov[f]} | {pct(R['core|p|0'])} | {pct(R['core|spo|0'])} | {pct(R['core|spo|2'])} | {min(ns)} to {max(ns)} | " + "; ".join(f"`{k}` ({v})" for k, v in cnt.most_common()) + " |")
    if any(p["cond"] == 3 for p in PARTS):
        md.append("\n## Condition 3: core field per participant, facts with no field in the Cairn models\n")
        for f in fids:
            if cov[f] != "field":
                R = out["conditions"][3]["facts"][f]
                md.append(f"- **{f}** ({cov[f]}): " + "; ".join(f"{p}: `{v}`" for p, v in R["core_field"].items()))
    json.dump(out, open(os.path.join(RUN, "..", "results.json"), "w"), indent=1, default=str)
    print("\n".join(md))


if __name__ == "__main__":
    main()
