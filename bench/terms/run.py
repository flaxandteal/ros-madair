#!/usr/bin/env python3
"""Term-resolution spike: score every method on the labelled query sets.

  python run.py concepts   # AAT Materials+Colors (+ synthetic Gold graft)
  python run.py schema     # model graphs and nodes

Writes results/<domain>.json.gz (per-query top-5 for every method, tuned
parameters, metrics). report.py turns those into the Markdown tables.

Methods (see docs/design/term-resolution-spike.md):
  C  lexical only           lex-leaf, lex-path, BM25 over scope notes
  A  static word vectors    leaf, bag (bonn-style, 3 weightings), compose, hybrid
  B  sentence model         leaf, path string (2 renderings), compose, hybrid
  def      "definition channel": query against scope-note vectors only
  routed   name channel (lex-path / hybrid) unless its top candidate has no
           lexical grounding, then the definition channel
Switches: +alt (alt labels / aliases), +onto (ontology class + property labels;
          schema only).
"""
import gzip, itertools, json, os, sys, time
import numpy as np
import termlib as T

EPS = 1e-6
ALT_W = 0.95     # an alt-label / alias / ontology-label match is worth a little less than a preferred-label match

def group_of(c):
    """Query classes -> the four headline groups (plus ontology-anchored for schema)."""
    if c.endswith("bare"): return "bare"
    if c.endswith("para") or c == "s-graph": return "describe"
    if c == "s-onto": return "onto"
    if c.startswith(("homo-", "gold-", "s-flat", "s-struct")): return "context"
    return "name"

def parse(q):
    """-> leaf text, context segments (nearest LAST), flat text, structured?"""
    if q["ctx"]:
        return q["q"], [q["ctx"]], q["q"] + " " + q["ctx"], True
    if "/" in q["q"]:
        parts = [p.strip() for p in q["q"].split("/") if p.strip()]
        return parts[-1], parts[:-1], " ".join(parts), True
    return q["q"], [], q["q"], False

def pairs(s):
    """[(surface, stem)] of the normalised tokens."""
    return [(t, T.stem(t)) for t in T.norm(s).split()]

class Index:
    """Per (vocabulary, supplier): one vector per distinct string, ancestor table,
    lexical matrices. Switches choose which extra strings count as leaf evidence."""
    def __init__(self, voc, sup):
        self.voc, self.sup = voc, sup
        rows = voc.rows
        strings, sidx = [], {}
        def sid(s):
            if s not in sidx:
                sidx[s] = len(strings); strings.append(s)
            return sidx[s]
        self.lab = np.array([sid(r["label"]) for r in rows])
        self.extra = {"alt": ([], []), "onto": ([], [])}       # kind -> (owner, string id)
        for i, r in enumerate(rows):
            for a in r["alt"]:
                self.extra["alt"][0].append(i); self.extra["alt"][1].append(sid(a))
            for a in r["ctx_extra"]:
                self.extra["onto"][0].append(i); self.extra["onto"][1].append(sid(a))
        self.strings = strings
        self.U = sup.embed(strings, kind="label") if sup else None
        # definition channel: the scope note / description; items without one fall back to "label (near ancestors)"
        self.def_text = [r["note"] or (r["label"] + (" (" + "; ".join(rows[j]["label"] for j in voc.anc[i][:3]) + ")" if voc.anc[i] else ""))
                         for i, r in enumerate(rows)]
        self.DEF = sup.embed(self.def_text, kind="note") if sup else None
        self.bm25 = T.BM25(self.def_text)
        D = max(1, voc.depth_max)
        self.ANC = np.full((voc.n, D), -1, dtype=int)            # item index of d-th ancestor
        for i, a in enumerate(voc.anc):
            self.ANC[i, :len(a)] = a
        self.lex = T.Lex(strings)
        self.stoks = self.lex.tokl
        self._sims, self._q, self._ctx = {}, {}, {}
        self.set_switches()

    def set_switches(self, alt=False, onto=False):
        own, sx = [], []
        for k, on in (("alt", alt), ("onto", onto)):
            if on:
                own += self.extra[k][0]; sx += self.extra[k][1]
        self.x_owner, self.x_sid = np.array(own, dtype=int), np.array(sx, dtype=int)
        # string id -> owners (for the residual logic)
        self.owners = {}
        for i, s in enumerate(self.lab):
            self.owners.setdefault(int(s), []).append(i)
        self.owners = {k: [(o, 1.0) for o in v] for k, v in self.owners.items()}
        for o, s in zip(own, sx):
            if not any(o == o2 for o2, _ in self.owners.get(int(s), ())):
                self.owners.setdefault(int(s), []).append((o, ALT_W))
        self._leafcache = {}

    # -- similarities over all strings, cached per text
    def qvec(self, text):
        if text not in self._q:
            self._q[text] = self.sup.embed([text], kind="query")[0]
        return self._q[text]

    def sem_strings(self, text):
        if text not in self._sims:
            self._sims[text] = self.U @ self.qvec(text)
        return self._sims[text]

    def per_item(self, s_strings):
        """max over the item's own leaf strings (label + enabled extras)."""
        leaf = s_strings[self.lab].copy()
        if len(self.x_owner):
            np.maximum.at(leaf, self.x_owner, ALT_W * s_strings[self.x_sid])
        return leaf

    def sem_leaf(self, text):
        return self.per_item(self.sem_strings(text))

    def def_sem(self, text):
        return self.DEF @ self.qvec(self.sup.instr + text)

    def lex_leaf(self, text):
        return self.per_item(self.lex.score(text))

    def ctx_of(self, kind, text, gamma):
        """cached: decayed best-ancestor similarity of `text`, lexical or semantic."""
        k = (kind, text, gamma)
        if k not in self._ctx:
            lx = np.maximum(self.lex_label(text), 0.9 * self.lex.contain(text)[self.lab])
            self._ctx[k] = self.ctx_from(lx if kind == "lex" else np.maximum(lx, self.sem_label(text)) if kind == "hyb"
                                         else self.sem_label(text), gamma)
        return self._ctx[k]

    def ctx_from(self, label_sims, gamma):
        """max over ancestors of gamma^(d-1) * sim(text, ancestor label)."""
        A = np.where(self.ANC >= 0, label_sims[np.maximum(self.ANC, 0)], 0.0)
        A = A * (gamma ** np.arange(self.ANC.shape[1]))[None, :]
        return A.max(1)

    def sem_label(self, text):
        return self.sem_strings(text)[self.lab]

    def lex_label(self, text):
        return self.lex.score(text)[self.lab]

# ---------------------------------------------------------------- methods
def m_lex_leaf(ix, q, P):
    leaf, segs, flat, st = parse(q)
    s = ix.lex_leaf(flat)
    return s, s, np.zeros_like(s)

def m_sem_leaf(ix, q, P):
    leaf, segs, flat, st = parse(q)
    s = ix.sem_leaf(flat)
    return s, s, np.zeros_like(s)

def m_def(ix, q, P):
    """Definition channel only: the query against scope-note vectors (or BM25 over the notes)."""
    flat = parse(q)[2]
    s = ix.bm25.score(flat) if P["defkind"] == "bm25" else ix.def_sem(flat)
    return s, s, np.zeros_like(s)

def m_routed(ix, q, P):
    """Name channel unless its top candidate has lexical grounding below tau; then the definition channel."""
    s, leaf, ctx = m_compose(ix, q, P)
    g = float(ix.last_lexg[int(np.argmax(s))])
    flat = parse(q)[2]
    wordy = len(T.content(T.toks(flat))) >= 3          # a description, not a (misspelt) name
    ix.last_route = "def" if (g < P["tau"] and wordy) else "name"
    if ix.last_route == "name":
        return s, leaf, ctx
    return m_def(ix, q, P)

def m_vec(ix, q, P):
    """(ii) one prebuilt vector per item (path string or ancestor bag)."""
    leaf, segs, flat, st = parse(q)
    qv = ix.bagq(flat) if P.get("bonn_adj") else ix.qvec(flat)
    s = ix.PV[P["pv"]] @ qv
    if P.get("bonn_adj"):
        s = s * ix.SIG[P["pv"]]
    a = P.get("alpha", 0.0)
    if a:
        s = a * ix.lex_leaf(flat) + (1 - a) * s
    return s, s, np.zeros_like(s)

def m_compose(ix, q, P):
    """(iii)/(iv)/C-ii: leaf evidence + lam * decayed ancestor context.

    mode sem: semantic leaf and context, no lexical evidence.
    mode lex: lexical leaf and lexical context.
    mode hyb: leaf = alpha*lex + (1-alpha)*sem, context semantic.
    Flat queries in lex/hyb ("gold metal"): for a candidate whose label shares
    tokens with the query, the shared tokens are read as the leaf guess and the
    rest of the query as its context ("split" reading). The split reading is
    blended with the whole-query ("base") reading by w = coverage^beta, where
    coverage = share of the query's content tokens the label accounts for, so a
    label that explains the whole query gets full credit and a one-word hit
    inside a long description gets little.
    """
    mode, lam, gam = P["mode"], P["lam"], P["gamma"]
    al = {"sem": 0.0, "lex": 1.0}.get(mode, P.get("alpha", 0.5))
    beta = P.get("beta", 1.0)
    kind = mode      # context evidence: lexical (lex), semantic (sem), or the better of the two (hyb)
    leaf_t, segs, flat, st = parse(q)
    def leafev(text):
        k = (mode, al, text)
        if k not in ix._leafcache:
            l = np.zeros(ix.voc.n, np.float32)
            if al > 0: l = l + al * ix.lex_leaf(text)
            if al < 1: l = l + (1 - al) * ix.sem_leaf(text)
            ix._leafcache[k] = l
        return ix._leafcache[k]
    if st:
        leaf = leafev(leaf_t)
        ctx = np.mean([ix.ctx_of(kind, s, gam) for s in segs], axis=0)
        ix.last_lexg = ix.lex_leaf(leaf_t) if al > 0 else np.zeros(ix.voc.n, np.float32)
        return leaf + lam * ctx, leaf, ctx
    leaf = leafev(flat).copy()
    ctx = np.zeros(ix.voc.n, np.float32) if mode == "lex" else ix.ctx_of(kind, flat, gam).copy()
    score = leaf + lam * ctx
    if mode == "sem":
        ix.last_lexg = np.zeros(ix.voc.n, np.float32)
        return score, leaf, ctx
    lexq = ix.lex_leaf(flat)
    lexg = lexq.copy()
    leaf0, ctx0 = leaf.copy(), ctx.copy()
    pq = pairs(flat)
    cq = [p for p in pq if p[1] not in T.STOP] or pq
    qstems = {p[1] for p in cq}
    tv = np.zeros(ix.lex.T.shape[1], np.float32)
    for t in qstems:
        if t in ix.lex.tv: tv[ix.lex.tv[t]] = 1
    for j in np.nonzero(ix.lex.T @ tv)[0]:
        own = ix.owners.get(int(j))
        if not own:
            continue
        lt = ix.stoks[j]
        matched = [p[0] for p in cq if p[1] in lt]
        resid = [p[0] for p in cq if p[1] not in lt]
        w = (len(matched) / len(cq)) ** beta
        mstr = " ".join(matched)
        lx = float(ix.lex.score(mstr)[j])
        l = al * lx
        if al < 1:
            l += (1 - al) * ix.sem_strings(mstr)[j]
        cvec = ix.ctx_of(kind, " ".join(resid), gam) if resid else None
        for o, aw in own:
            c = cvec[o] if resid else 1.0
            lf = w * l * aw + (1 - w) * leaf0[o]
            cx = w * c + (1 - w) * ctx0[o]
            if lf + lam * cx > score[o]:
                score[o], leaf[o], ctx[o] = lf + lam * cx, lf, cx
                lexg[o] = w * lx * aw + (1 - w) * lexq[o]
    ix.last_lexg = lexg
    return score, leaf, ctx

# ---------------------------------------------------------------- prebuilt per-item vectors (ii)
def build_item_vectors(ix, onto=False):
    voc, sup = ix.voc, ix.sup
    rows = voc.rows
    ix.PV, ix.SIG = {}, {}
    def extra(i):
        return (" [" + "; ".join(rows[i]["ctx_extra"]) + "]") if (onto and rows[i]["ctx_extra"]) else ""
    if isinstance(sup, T.Sentence):
        full = [voc.path(i) + extra(i) for i in range(voc.n)]
        short = [rows[i]["label"] + (" (" + "; ".join(rows[j]["label"] for j in voc.anc[i][:3]) + ")" if voc.anc[i] else "")
                 + extra(i) for i in range(voc.n)]
        ix.PV["path-full"] = sup.embed(full)
        ix.PV["path-short"] = sup.embed(short)
        return
    # static: bonn-style weighted bag of words over leaf + ancestors
    import collections
    wc = collections.Counter()
    for r in rows:
        for t in set(sup.tokens(r["label"])):
            wc[T.stem(t.lower())] += 1
    total = sum(wc.values())
    ix.wscale = lambda w: 0.25 + 0.75 * np.exp(1000.0 * (1 - wc.get(T.stem(w.lower()), 1)) / total)
    def bagq(text):
        v = sup.raw(text, weights=ix.wscale)
        n = np.linalg.norm(v)
        return v / n if n > 0 else v
    ix.bagq = bagq
    schemes = {
        "bag-bonn": lambda d: 1.0 if d == 0 else 2.0,                 # ancestors outweigh the leaf (bonn C=2,SC=2,SSC=1)
        "bag-leafheavy": lambda d: 4.0 if d == 0 else 2.0 * 0.5 ** (d - 1),
        "bag-flat": lambda d: 1.0,
    }
    wv = {}
    def words(i):
        if i not in wv:
            txt = rows[i]["label"] + (" " + " ".join(rows[i]["ctx_extra"]) if onto else "")
            wv[i] = [v for v in (sup.word(t) for t in sup.tokens(txt)) if v is not None]
        return wv[i]
    for name, wf in schemes.items():
        M = np.zeros((voc.n, sup.dim), np.float32); sig = np.ones(voc.n, np.float32)
        for i in range(voc.n):
            acc, wsum = np.zeros(sup.dim, np.float32), 0.0
            for d, j in enumerate([i] + voc.anc[i]):
                for v in words(j):
                    acc += wf(d) * v; wsum += wf(d)
            if wsum:
                acc /= wsum
            n = np.linalg.norm(acc)
            sig[i] = n
            M[i] = acc / n if n > 0 else acc
        med = np.median(sig[sig > 0])
        ix.PV[name] = M
        ix.SIG[name] = np.clip(sig / med, 0.5, 1.25)   # bonn "significance", rescaled to this model

# ---------------------------------------------------------------- evaluation
def rank_of(scores, tix):
    """Pessimistic rank of the best target (ties with non-targets count against)."""
    tset = set(tix)
    best = None
    for t in tix:
        st = scores[t]
        above = int((scores > st + EPS).sum())
        tied = int(((np.abs(scores - st) <= EPS)).sum()) - sum(1 for u in tset if abs(scores[u] - st) <= EPS)
        r = 1 + above + tied
        best = r if best is None else min(best, r)
    return best

def bare_eval(scores, tix):
    """Bare homonym: (top-1 is a sense, all senses fill the top |T| places)."""
    tmin, tmax = min(scores[t] for t in tix), max(scores[t] for t in tix)
    top1 = tmax >= scores.max() - EPS
    mask = np.ones(len(scores), bool); mask[list(tix)] = False
    allk = not bool((scores[mask] >= tmin - EPS).any())
    return bool(top1), bool(allk)

def is_bare(c):
    return c.endswith("bare")

def evaluate(ix, fn, P, queries, keep=0):
    out = []
    for q in queries:
        ix.last_route = None
        s, leaf, ctx = fn(ix, q, P)
        r = dict(rank=rank_of(s, q["tix"]))
        if ix.last_route:
            r["route"] = ix.last_route
        if is_bare(q["cls"]):
            r["top1"], r["allk"] = bare_eval(s, q["tix"])
        if keep:
            top = np.argsort(-s, kind="stable")[:keep]
            r["top"] = [(int(i), round(float(s[i]), 4), round(float(leaf[i]), 4), round(float(ctx[i]), 4)) for i in top]
            # every candidate within 0.15 of the top (for the ambiguity rules), capped
            near = np.nonzero(s >= s.max() - 0.15)[0]
            near = near[np.argsort(-s[near], kind="stable")][:40]
            r["near"] = [(int(i), round(float(s[i]), 4), round(float(leaf[i]), 4)) for i in near]
            r["mu"], r["sd"] = float(s.mean()), float(s.std())
        out.append(r)
    return out

def top1_score(res, queries):
    """Objective for tuning: mean over the query GROUPS of top-1 (bare: top-1 is a sense)."""
    by = {}
    for r, q in zip(res, queries):
        ok = r["top1"] if is_bare(q["cls"]) else r["rank"] == 1
        by.setdefault(group_of(q["cls"]), []).append((ok, 1.0 / r["rank"]))
    return (np.mean([np.mean([a for a, _ in v]) for v in by.values()]),
            np.mean([np.mean([b for _, b in v]) for v in by.values()]))

def tune(ix, fn, base, grid, dev):
    best = None
    keys = list(grid)
    for vals in itertools.product(*[grid[k] for k in keys]):
        P = dict(base, **dict(zip(keys, vals)))
        sc = top1_score(evaluate(ix, fn, P, dev), dev)
        if best is None or sc > best[0]:
            best = (sc, P)
    return best[1]

# ---------------------------------------------------------------- main
def main(domain):
    t0 = time.time()
    if domain == "concepts":
        voc = T.Vocab(T.load_concepts())
        queries = T.resolve_concept_targets(voc, T.load_queries(os.path.join(T.HERE, "queries", "concepts.psv")))
        switch_sets = [dict(), dict(alt=True)]
    else:
        voc = T.Vocab(T.load_schema())
        queries = T.resolve_schema_targets(voc, T.load_queries(os.path.join(T.HERE, "queries", "schema.psv")))
        switch_sets = [dict(), dict(alt=True), dict(onto=True), dict(alt=True, onto=True)]
    for q in queries:
        q["split"] = T.split_of(q)
    dev = [q for q in queries if q["split"] == "dev"]
    print(domain, voc.n, "items;", len(queries), "queries;", len(dev), "dev", flush=True)

    G_lam, G_gam, G_al, G_beta = [0.1, 0.2, 0.3, 0.5, 0.8], [0.6, 0.8, 1.0], [0.3, 0.5, 0.7], [0.5, 1.0, 2.0]
    G_tau = [0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8]
    results, meta, sens = {}, {}, {}

    def run(name, ix, fn, base, grid):
        P = tune(ix, fn, base, grid, dev) if grid else base
        results[name] = evaluate(ix, fn, P, queries, keep=5)
        meta[name] = {k: v for k, v in P.items()}
        a = top1_score(results[name], queries)
        print("  %-36s top1(groups)=%.3f mrr=%.3f  %s  [%.0fs]" % (name, a[0], a[1], P, time.time() - t0), flush=True)
        return P

    def sw(s):
        return "".join("+" + k for k in ("alt", "onto") if s.get(k))

    # C: lexical only
    ixl = Index(voc, None)
    run("C def-bm25 (notes only)", ixl, m_def, dict(defkind="bm25"), None)
    for s in switch_sets:
        ixl.set_switches(**s)
        run("C lex-leaf" + sw(s), ixl, m_lex_leaf, {}, None)
        P = run("C lex-path" + sw(s), ixl, m_compose, dict(mode="lex"), dict(lam=G_lam, gamma=G_gam, beta=G_beta))
        run("C routed lex-path%s → bm25" % sw(s), ixl, m_routed, dict(P, defkind="bm25"), dict(tau=G_tau))

    oov, timing = {}, {}
    for tag, sup in (("A static", T.Static()), ("B bge", T.Sentence())):
        t1 = time.time()
        ix = Index(voc, sup)
        timing[tag] = dict(build_index_s=round(time.time() - t1, 1), strings=len(ix.strings), def_texts=len(ix.def_text))
        run(tag + " def (notes only)", ix, m_def, dict(defkind="sem"), None)
        for s in switch_sets:
            ix.set_switches(**s)
            run(tag + " (i) leaf" + sw(s), ix, m_sem_leaf, {}, None)
            run(tag + " (iii) compose" + sw(s), ix, m_compose, dict(mode="sem"), dict(lam=G_lam, gamma=G_gam))
            P = run(tag + " (iv) hybrid" + sw(s), ix, m_compose, dict(mode="hyb"),
                    dict(lam=G_lam, gamma=G_gam, alpha=G_al, beta=G_beta))
            run("%s routed hybrid%s → def" % (tag, sw(s)), ix, m_routed, dict(P, defkind="sem"), dict(tau=G_tau))
            # sensitivity of the hierarchy weight and decay, everything else fixed (all queries)
            g = {}
            for lam in [0.0, 0.05] + G_lam + [1.2]:
                for gam in [0.4] + G_gam:
                    res = evaluate(ix, m_compose, dict(P, lam=lam, gamma=gam), queries)
                    by = {}
                    for r_, q_ in zip(res, queries):
                        by.setdefault(group_of(q_["cls"]), []).append(r_["top1"] if is_bare(q_["cls"]) else r_["rank"] == 1)
                    g["%s,%s" % (lam, gam)] = {k: round(float(np.mean(v)), 3) for k, v in by.items()}
            sens[tag + " (iv) hybrid" + sw(s)] = g
        for onto in ([False, True] if domain == "schema" else [False]):
            ix.set_switches(onto=onto)
            build_item_vectors(ix, onto=onto)
            o = "+onto" if onto else ""
            for pv in ix.PV:
                run("%s (ii) %s%s" % (tag, pv, o), ix, m_vec, dict(pv=pv), None)
                run("%s (ii) %s+lex%s" % (tag, pv, o), ix, m_vec, dict(pv=pv), dict(alpha=G_al))
            if tag == "A static":
                run("A static (ii) bag-bonn+adj" + o, ix, m_vec, dict(pv="bag-bonn", bonn_adj=True), None)
        if isinstance(sup, T.Static):
            oov = {k: dict(seen=len(sup.seen.get(k, ())), oov=sorted(sup.oov.get(k, ()))) for k in sup.seen}
        else:
            sup.save()
    out = dict(domain=domain, n_items=voc.n,
               items={i: dict(id=voc.ids[i], path=voc.path(i), qualifier=voc.rows[i]["qualifier"]) for i in
                      sorted({t[0] for r in results.values() for x in r for t in x["top"]} |
                             {t[0] for r in results.values() for x in r for t in x["near"]} |
                             {t for q in queries for t in q["tix"]})},
               queries=[dict(cls=q["cls"], q=q["q"], ctx=q["ctx"], tix=q["tix"], split=q["split"]) for q in queries],
               params=meta, results=results, oov=oov, timing=timing, sensitivity=sens)
    os.makedirs(os.path.join(T.HERE, "results"), exist_ok=True)
    with gzip.open(os.path.join(T.HERE, "results", domain + ".json.gz"), "wt") as f:
        json.dump(out, f)
    print("done", time.time() - t0)

if __name__ == "__main__":
    main(sys.argv[1])
